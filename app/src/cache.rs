use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::Image;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::nav::Route;

pub const ME_AGE: Duration = Duration::from_secs(24 * 3600);
pub const LIBRARY_AGE: Duration = Duration::from_secs(30 * 60);
pub const HOME_AGE: Duration = Duration::from_secs(10 * 60);
pub const PAGE_AGE: Duration = Duration::from_secs(3600);
pub const PROFILE_AGE: Duration = Duration::from_secs(24 * 3600);
pub const SONG_AGE: Duration = Duration::from_secs(90 * 24 * 3600);
pub const ME: &str = "me";
pub const LIBRARY: &str = "library";
pub const HOME: &str = "home";
pub const PROFILE: &str = "profile";

pub const COVER_IDLE: Duration = Duration::from_secs(60);
pub const COVER_SWEEP: Duration = Duration::from_secs(30);
const COVERS_KEPT: usize = 400;

#[derive(Debug, PartialEq)]
enum Stale {
    Picture,
    Everything,
}

fn stale_covers<K>(mut uses: Vec<(K, Instant, bool)>, now: Instant) -> Vec<(K, Stale)> {
    uses.sort_by_key(|&(_, used, on_screen)| std::cmp::Reverse((on_screen, used)));
    uses.into_iter()
        .enumerate()
        .filter(|(_, (_, used, on_screen))| !on_screen && now.saturating_duration_since(*used) >= COVER_IDLE)
        .map(|(rank, (key, ..))| (key, if rank < COVERS_KEPT { Stale::Picture } else { Stale::Everything }))
        .collect()
}

struct Cover {
    image: Arc<Image>,
    used: Instant,
    frame: u64,
    decoded: bool,
}

#[derive(Default)]
pub struct Covers {
    held: HashMap<String, Cover>,
    requested: HashSet<String>,
    frame: u64,
}

impl Covers {
    pub fn new_frame(&mut self) {
        self.frame += 1;
    }

    pub fn get(&mut self, url: &str, now: Instant) -> Option<Arc<Image>> {
        let cover = self.held.get_mut(url)?;
        (cover.used, cover.frame, cover.decoded) = (now, self.frame, true);
        Some(cover.image.clone())
    }

    pub fn request(&mut self, url: &str) -> bool {
        self.requested.insert(url.to_owned())
    }

    pub fn put(&mut self, url: String, image: Arc<Image>, now: Instant) {
        self.held.insert(url, Cover { image, used: now, frame: 0, decoded: false });
    }

    pub fn sweep(&mut self, now: Instant) -> Vec<Arc<Image>> {
        let uses = self.held.iter().map(|(url, c)| (url.clone(), c.used, c.frame == self.frame)).collect();
        let mut released = Vec::new();
        for (url, stale) in stale_covers(uses, now) {
            let gone = match stale {
                Stale::Picture => self.held.get_mut(&url).and_then(|c| std::mem::take(&mut c.decoded).then(|| c.image.clone())),
                Stale::Everything => {
                    self.requested.remove(&url);
                    self.held.remove(&url).filter(|c| c.decoded).map(|c| c.image)
                }
            };
            released.extend(gone);
        }
        released.retain(|image| !self.held.values().any(|c| c.frame == self.frame && c.image.id() == image.id()));
        released
    }
}

#[derive(Serialize, Deserialize)]
struct Entry<T> {
    saved_at: u64,
    data: T,
}

pub struct Cached<T> {
    pub data: T,
    pub fresh: bool,
}

fn dir() -> Option<PathBuf> {
    crate::system::app_dir().map(|d| d.join("cache"))
}

fn file(key: &str) -> Option<PathBuf> {
    let name: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    dir().map(|d| d.join(format!("{name}.json")))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn fresh(saved_at: u64, now: u64, max_age: Duration) -> bool {
    now.saturating_sub(saved_at) < max_age.as_secs()
}

pub fn page_key(route: &Route) -> Option<String> {
    let (kind, id) = match route {
        Route::Liked => ("liked", ""),
        Route::Playlist(id) => ("playlist", id.as_str()),
        Route::Album(id) => ("album", id.as_str()),
        Route::Artist(id) => ("artist", id.as_str()),
        Route::Show(id) => ("show", id.as_str()),
        Route::Home | Route::Search(_) | Route::Settings | Route::Profile | Route::Dj => return None,
    };
    Some(format!("page-{kind}-{id}"))
}

pub fn members_key(playlist_id: &str) -> String {
    format!("members-{playlist_id}")
}

pub fn song_key(id: &str) -> String {
    format!("song-{id}")
}

pub fn heard_key(uri: &str) -> String {
    format!("heard-{uri}")
}

pub fn load<T: DeserializeOwned>(key: &str, max_age: Duration) -> Option<Cached<T>> {
    let bytes = std::fs::read(file(key)?).ok()?;
    let entry: Entry<T> = serde_json::from_slice(&bytes).ok()?;
    Some(Cached { fresh: fresh(entry.saved_at, now(), max_age), data: entry.data })
}

pub fn save<T: Serialize>(key: &str, data: &T) {
    let Some(path) = file(key) else { return };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(&Entry { saved_at: now(), data }) {
        let _ = std::fs::write(path, bytes);
    }
}

pub fn forget(key: &str) {
    if let Some(path) = file(key) {
        let _ = std::fs::remove_file(path);
    }
}

pub fn clear() {
    if let Some(d) = dir() {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_covers_lose_their_picture_and_the_oldest_go_entirely() {
        let start = Instant::now();
        let now = start + Duration::from_secs(1000);
        let mut uses: Vec<(usize, Instant, bool)> =
            (0..COVERS_KEPT + 5).map(|i| (i, start + Duration::from_secs(i as u64), false)).collect();
        uses.push((9000, start, true));
        uses.push((9001, now - COVER_IDLE + Duration::from_secs(1), false));
        let stale = stale_covers(uses, now);
        let of = |key| stale.iter().find(|(k, _)| *k == key).map(|(_, s)| s);
        assert_eq!(of(9000), None, "a cover on screen stays however long ago it was asked for");
        assert_eq!(of(9001), None, "a cover used under a minute ago stays");
        assert_eq!(of(COVERS_KEPT + 4), Some(&Stale::Picture));
        let gone: Vec<usize> = stale.iter().filter(|(_, s)| *s == Stale::Everything).map(|(k, _)| *k).collect();
        assert_eq!(gone, [6, 5, 4, 3, 2, 1, 0], "only those beyond the most recent covers lose their bytes");
    }

    #[test]
    fn entries_go_stale_after_their_age() {
        assert!(fresh(100, 150, Duration::from_secs(60)));
        assert!(!fresh(100, 160, Duration::from_secs(60)));
        assert!(fresh(200, 150, Duration::from_secs(60)));
    }

    #[test]
    fn page_keys_are_file_safe_and_distinct() {
        assert_eq!(page_key(&Route::Album("a1".into())).as_deref(), Some("page-album-a1"));
        assert_eq!(page_key(&Route::Liked).as_deref(), Some("page-liked-"));
        assert_eq!(page_key(&Route::Home), None);
        assert!(file("page-album-a1").is_some_and(|p| p.ends_with("page-album-a1.json")));
    }
}
