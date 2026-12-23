use crate::web_api::library::Track;

#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub uri: String,
    pub name: String,
    pub artists: String,
    pub cover: Option<String>,
}

impl From<&Track> for Held {
    fn from(t: &Track) -> Self {
        Self { uri: t.uri.clone(), name: t.name.clone(), artists: t.artist_line(), cover: t.art.clone().or_else(|| t.cover.clone()) }
    }
}

struct Handed {
    uri: String,
    at: f64,
    during: Option<String>,
}

#[derive(Default)]
pub struct Queue {
    items: Vec<Held>,
    handed: Option<Handed>,
    skips: usize,
    paused: bool,
}

pub const HANDOFF_MS: f64 = 10_000.;
const LOST_MS: f64 = 5_000.;
const SKIP_WAIT_MS: f64 = 3_000.;

impl Queue {
    pub fn items(&self) -> &[Held] {
        &self.items
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn push(&mut self, item: Held) {
        self.items.push(item);
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
        }
    }

    pub fn move_item(&mut self, from: usize, to: usize) {
        if from < self.items.len() {
            let item = self.items.remove(from);
            self.items.insert(to.min(self.items.len()), item);
        }
    }

    fn hand(&mut self, current: Option<&str>, now_ms: f64) -> String {
        let uri = self.items.remove(0).uri;
        self.handed = Some(Handed { uri: uri.clone(), at: now_ms, during: current.map(str::to_owned) });
        uri
    }

    pub fn due(&mut self, remaining_ms: f64, current: Option<&str>, now_ms: f64) -> Option<String> {
        if remaining_ms > HANDOFF_MS {
            return None;
        }
        self.for_skip(current, now_ms)
    }

    pub fn for_skip(&mut self, current: Option<&str>, now_ms: f64) -> Option<String> {
        if self.paused || self.handed.is_some() || self.items.is_empty() {
            return None;
        }
        Some(self.hand(current, now_ms))
    }

    pub fn jump(&mut self, index: usize, current: Option<&str>, now_ms: f64) -> Option<String> {
        if self.paused || index >= self.items.len() {
            return None;
        }
        self.add_skips(1 + usize::from(self.handed.is_some()));
        self.items.drain(..index);
        Some(self.hand(current, now_ms))
    }

    pub fn add_skips(&mut self, n: usize) {
        self.skips += n;
    }

    pub fn ready_skips(&mut self, upcoming: &[&str], now_ms: f64) -> usize {
        let ready = match &self.handed {
            Some(h) => upcoming.contains(&h.uri.as_str()) || now_ms - h.at >= SKIP_WAIT_MS,
            None => true,
        };
        if ready { std::mem::take(&mut self.skips) } else { 0 }
    }

    pub fn sync(&mut self, current: Option<&str>, upcoming: &[&str], now_ms: f64) {
        if let Some(h) = &self.handed {
            let started = current == Some(h.uri.as_str());
            let moved_on = current != h.during.as_deref();
            let lost = moved_on && !upcoming.contains(&h.uri.as_str()) && now_ms - h.at > LOST_MS;
            if started || lost {
                self.handed = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(uri: &str) -> Held {
        Held { uri: uri.into(), name: uri.into(), artists: String::new(), cover: None }
    }

    fn queue(uris: &[&str]) -> Queue {
        let mut q = Queue::default();
        uris.iter().for_each(|u| q.push(held(u)));
        q
    }

    fn uris(q: &Queue) -> Vec<&str> {
        q.items().iter().map(|h| h.uri.as_str()).collect()
    }

    #[test]
    fn hands_one_song_near_the_end_and_waits_for_it() {
        let mut q = queue(&["a", "b"]);
        assert_eq!(q.due(30_000., Some("x"), 0.), None);
        assert_eq!(q.due(9_000., Some("x"), 0.).as_deref(), Some("a"));
        assert_eq!(q.due(1_000., Some("x"), 0.), None);
        q.sync(Some("x"), &[], 8_000.);
        assert_eq!(q.due(1_000., Some("x"), 8_000.), None);
        q.sync(Some("a"), &[], 9_000.);
        assert_eq!(q.due(5_000., Some("a"), 9_000.).as_deref(), Some("b"));
    }

    #[test]
    fn a_handoff_spotify_never_shows_is_given_up() {
        let mut q = queue(&["a", "b"]);
        q.for_skip(Some("x"), 0.);
        q.sync(Some("y"), &[], 1_000.);
        assert_eq!(q.for_skip(Some("y"), 1_000.), None);
        q.sync(Some("y"), &[], 6_000.);
        assert_eq!(q.for_skip(Some("y"), 6_000.).as_deref(), Some("b"));
    }

    #[test]
    fn reorder_and_remove_change_what_comes_next() {
        let mut q = queue(&["a", "b", "c"]);
        q.move_item(2, 0);
        assert_eq!(uris(&q), ["c", "a", "b"]);
        q.move_item(0, 9);
        assert_eq!(uris(&q), ["a", "b", "c"]);
        q.remove(1);
        assert_eq!(uris(&q), ["a", "c"]);
        assert_eq!(q.for_skip(None, 0.).as_deref(), Some("a"));
    }

    #[test]
    fn jumping_drops_earlier_songs_and_skips_past_a_handed_one() {
        let mut q = queue(&["a", "b", "c", "d"]);
        assert_eq!(q.jump(1, None, 0.).as_deref(), Some("b"));
        assert_eq!(q.ready_skips(&["b"], 0.), 1);
        assert_eq!(uris(&q), ["c", "d"]);
        assert_eq!(q.jump(1, None, 0.).as_deref(), Some("d"));
        assert_eq!(q.ready_skips(&["b", "d"], 0.), 2);
        assert!(q.items().is_empty());
    }

    #[test]
    fn skips_wait_until_spotify_shows_the_handed_song() {
        let mut q = queue(&["a", "b"]);
        q.jump(1, Some("x"), 0.);
        assert_eq!(q.ready_skips(&[], 500.), 0);
        assert_eq!(q.ready_skips(&["b"], 600.), 1);
        assert_eq!(q.ready_skips(&["b"], 700.), 0);
    }

    #[test]
    fn skips_go_anyway_when_the_song_never_shows() {
        let mut q = queue(&["a"]);
        q.for_skip(Some("x"), 0.);
        q.add_skips(1);
        assert_eq!(q.ready_skips(&[], 2_000.), 0);
        assert_eq!(q.ready_skips(&[], 3_000.), 1);
    }

    #[test]
    fn held_queue_waits_during_a_jam() {
        let mut q = queue(&["a", "b"]);
        q.set_paused(true);
        assert_eq!(q.due(1_000., Some("x"), 0.), None);
        assert_eq!(q.for_skip(Some("x"), 0.), None);
        assert_eq!(q.jump(1, Some("x"), 0.), None);
        assert_eq!(q.ready_skips(&[], 5_000.), 0);
        assert_eq!(uris(&q), ["a", "b"]);
        q.set_paused(false);
        assert_eq!(q.due(1_000., Some("x"), 0.).as_deref(), Some("a"));
    }
}
