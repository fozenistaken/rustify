#[cfg(target_os = "windows")]
macro_rules! command {
    () => {
        "Ctrl"
    };
}
#[cfg(target_os = "macos")]
macro_rules! command {
    () => {
        "Cmd"
    };
}
#[cfg(target_os = "windows")]
macro_rules! option {
    () => {
        "Alt"
    };
}
#[cfg(target_os = "macos")]
macro_rules! option {
    () => {
        "Option"
    };
}
#[cfg(target_os = "windows")]
macro_rules! primary {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}
#[cfg(target_os = "macos")]
macro_rules! primary {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}

pub mod add;
pub mod dialog;
pub mod dj;
mod dj_crate;
mod dj_keys;
mod dj_page;
mod dj_scene;
mod dj_midi;
mod dj_mix;
mod dj_set;
mod dj_sets;
pub mod effects;
pub mod equalizer;
pub mod jam;
pub mod keys;
pub mod leave;
pub mod library;
pub mod menu;
pub mod overlay;
pub mod pages;
pub mod pills;
pub mod hero;
pub mod search;
pub mod player_bar;
pub mod shell;
pub mod scroll;
pub mod settings;
mod pull;
pub mod setup;
pub mod side;
pub mod stuck;
pub mod text_input;
mod text_lines;
pub mod theme;
pub mod tracks;
pub mod zoom;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, Context, Div, Image, ImageFormat, IntoElement, ParentElement, Pixels, Rgba, Styled, div, img,
    svg,
};
use zoom::px;

use crate::backend::{Msg, Request};
use crate::cache::{COVER_SWEEP, Covers};
use crate::nav::{History, Route};
use crate::player::{Command, Event};
use crate::player::soloist::Update;
use crate::state::Playback;
use crate::player::Position;
use crate::web_api::player::{Device, Remote};
use crate::web_api::library::{Card, Home, Library, Me, PageData, Profile, SearchResults, Track};

const PENDING_PLAYLIST: &str = "spotify:playlist:pending:";

fn hide_unliked(page: &mut PageData, unliked: &mut HashMap<String, (usize, Track)>) {
    unliked.retain(|uri, _| page.remove_track(uri).is_some() || !page.complete);
}

fn merge_library(old: Option<&Library>, mut new: Library, deleting: &mut HashSet<String>) -> Library {
    deleting.retain(|uri| new.playlists.iter().any(|c| &c.uri == uri));
    new.playlists.retain(|c| !deleting.contains(&c.uri));
    if let Some(old) = old {
        let pending = old.playlists.iter().filter(|c| c.uri.starts_with(PENDING_PLAYLIST)).cloned();
        new.playlists.splice(0..0, pending);
    }
    new
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SideTab {
    #[default]
    Playing,
    Queue,
    Recent,
}

const VOLUME_ECHOES: std::time::Duration = std::time::Duration::from_secs(2);

pub struct Model {
    pub playback: Playback,
    pub me: Option<Me>,
    pub library: Option<Library>,
    pub pages: HashMap<Route, PageData>,
    pub page_errors: HashMap<Route, String>,
    pub home: Option<Home>,
    pub home_error: Option<String>,
    pub profile: Option<Profile>,
    pub profile_error: Option<String>,
    pub search: Option<(String, SearchResults)>,
    pub saved: HashMap<String, bool>,
    pub history: History,
    pub notice: Option<String>,
    pub side_open: bool,
    pub devices_open: bool,
    pub fx_open: bool,
    pub pull: Option<pull::Pull>,
    deaf_since: Option<Instant>,
    stuck: stuck::Stuck,
    pub made: Vec<crate::made::Made>,
    pub sets: dj_set::SetDesk,
    pub dj: Option<dj::Dj>,
    go_back_to: Option<(dj::Place, Instant)>,
    pub fx: crate::effects::dsp::Params,
    pub add_open: bool,
    dismissed: Option<(gpui::Point<gpui::Pixels>, std::time::Instant)>,
    in_playlist: HashSet<(String, String)>,
    pub window_active: bool,
    pending_seq: u32,
    cancelled: HashSet<String>,
    deleting: HashSet<String>,
    unliked: HashMap<String, (usize, Track)>,
    pub gone: Vec<(Route, usize, Track)>,
    side_for_sheet: bool,
    pub go_to: Option<Route>,
    pub unmute_to: Option<u8>,
    volume_asked: Option<Instant>,
    pub side_tab: SideTab,
    pub prefs: crate::store::Prefs,
    pub overlay_shown: bool,
    pub remote: Option<Remote>,
    pub devices: Vec<Device>,
    pub devices_error: Option<String>,
    pub held: crate::queue::Queue,
    pub jam: Option<crate::jam::api::Jam>,
    pub jam_error: Option<String>,
    pub jam_signing_in: bool,
    pub jam_offer: Option<(String, Option<String>)>,
    pub jam_h: std::rc::Rc<std::cell::Cell<f32>>,
    pub jam_people_open: bool,
    jam_links_seen: HashSet<String>,
    jam_then_add: Option<String>,
    radio_for: Option<String>,
    members: HashMap<String, (String, HashSet<String>)>,
    notice_seq: u64,
    pub covers: Covers,
    sweeper: Option<gpui::Task<()>>,
    pub setup: setup::State,
    pub update: Option<crate::update::Found>,
    pub updating: Option<f32>,
    requests: async_channel::Sender<Request>,
}

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as f64
}

fn image_format(bytes: &[u8]) -> ImageFormat {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ImageFormat::Webp,
        [b'G', b'I', b'F', ..] => ImageFormat::Gif,
        _ => ImageFormat::Jpeg,
    }
}

impl Model {
    pub fn new(requests: async_channel::Sender<Request>) -> Self {
        let prefs = crate::store::Prefs::load();
        Self {
            playback: Playback::default(),
            me: None,
            library: None,
            pages: HashMap::new(),
            page_errors: HashMap::new(),
            home: None,
            home_error: None,
            profile: None,
            profile_error: None,
            search: None,
            saved: HashMap::new(),
            history: History::default(),
            notice: None,
            side_open: true,
            devices_open: false,
            fx_open: false,
            pull: None,
            go_back_to: None,
            deaf_since: None,
            stuck: Default::default(),
            made: Vec::new(),
            sets: Default::default(),
            dj: None,
            fx: Default::default(),
            add_open: false,
            dismissed: None,
            in_playlist: HashSet::new(),
            window_active: true,
            pending_seq: 0,
            cancelled: HashSet::new(),
            deleting: HashSet::new(),
            unliked: HashMap::new(),
            gone: Vec::new(),
            side_for_sheet: false,
            go_to: None,
            unmute_to: None,
            volume_asked: None,
            side_tab: SideTab::default(),
            prefs,
            overlay_shown: false,
            remote: None,
            devices: Vec::new(),
            devices_error: None,
            held: Default::default(),
            jam: None,
            jam_error: None,
            jam_signing_in: false,
            jam_offer: None,
            jam_h: Default::default(),
            jam_people_open: false,
            jam_links_seen: HashSet::new(),
            jam_then_add: None,
            radio_for: None,
            members: HashMap::new(),
            notice_seq: 0,
            covers: Covers::default(),
            sweeper: None,
            setup: Default::default(),
            update: None,
            updating: None,
            requests,
        }
    }

    pub fn request(&self, r: Request) {
        let _ = self.requests.try_send(r);
    }

    pub fn queue_add(&mut self, item: crate::queue::Held) {
        if self.jam_live() {
            self.jam_do(crate::jam::worker::Action::Add(item.uri));
            return;
        }
        self.held.push(item);
        self.feed_queue();
    }

    pub fn feed_queue(&mut self) {
        self.sync_queue();
        let now = now_ms();
        let duration = self.playback.duration_ms();
        if !self.playback.playing() || duration <= 0. {
            return;
        }
        let remaining = duration - self.playback.position_at(now);
        let current = self.playback.uri().map(str::to_owned);
        if let Some(uri) = self.held.due(remaining, current.as_deref(), now) {
            self.send_raw([Command::AddToQueue { uri }]);
        }
    }

    fn sync_queue(&mut self) {
        let now = now_ms();
        let upcoming: Vec<&str> = self.playback.upcoming.iter().map(|q| q.item.uri.as_str()).collect();
        let skips = self.held.ready_skips(&upcoming, now);
        self.held.sync(self.playback.uri(), &upcoming, now);
        self.send_raw(std::iter::repeat_n(Command::SkipNext, skips));
    }

    pub fn skip_next(&mut self) {
        if self.dj_waits() {
            self.load_next();
            return;
        }
        let current = self.playback.uri().map(str::to_owned);
        match self.held.for_skip(current.as_deref(), now_ms()) {
            Some(uri) => {
                self.held.add_skips(1);
                self.send([Command::AddToQueue { uri }]);
            }
            None => self.send([Command::SkipNext]),
        }
    }

    pub fn jump_held(&mut self, index: usize) {
        if self.dj_waits() {
            if let Some(song) = self.held.items().get(index).cloned() {
                self.load_song(song, None);
            }
            return;
        }
        let current = self.playback.uri().map(str::to_owned);
        if let Some(uri) = self.held.jump(index, current.as_deref(), now_ms()) {
            self.send([Command::AddToQueue { uri }]);
        }
    }

    pub fn skip_to(&mut self, index: usize) {
        if self.dj_waits() {
            if let Some(song) = self.playback.upcoming.get(index).map(|q| dj::held(&q.item)) {
                self.load_song(song, None);
            }
            return;
        }
        if index >= self.playback.upcoming.len() {
            return;
        }
        self.send(std::iter::repeat_n(Command::SkipNext, index + 1));
        self.playback.upcoming.drain(..=index);
    }

    pub fn check_saved(&mut self, uri: String) {
        match self.saved.get(&uri) {
            Some(&saved) => {
                if self.playback.uri() == Some(uri.as_str()) {
                    self.playback.saved = Some(saved);
                }
            }
            None => self.request(Request::CheckSaved(uri)),
        }
    }

    pub fn play_in(&mut self, context: Option<String>, uris: Vec<String>, track: String) {
        if self.dj_waits() {
            if context.is_some() || uris.len() > 1 {
                self.dj.iter_mut().for_each(|d| d.new_list());
            }
            self.dj_takes(self.known_song(&track), move |m| m.play_in(context, uris, track));
            return;
        }
        let lone = context.is_none() && uris.len() == 1 && uris[0] == track;
        if lone && self.dj.is_some() {
            self.send_raw([Command::Play { uri: Some(track) }]);
            return;
        }
        if lone && !self.prefs.autoplay_off && !self.jam_live() {
            let sign_in = !self.prefs.radio_asked;
            if sign_in {
                self.prefs.radio_asked = true;
                self.prefs.save();
            }
            self.radio_for = Some(track.clone());
            self.jam_do(crate::jam::worker::Action::Radio(track, sign_in));
            return;
        }
        self.radio_for = None;
        self.request(Request::PlayIn { context, uris, track, here: self.remote.is_none() });
    }

    fn radio_arrived(&mut self, track: String, playlist: Option<String>) {
        if self.radio_for.as_deref() != Some(track.as_str()) {
            return;
        }
        self.radio_for = None;
        let uris = if playlist.is_some() { Vec::new() } else { vec![track.clone()] };
        self.request(Request::PlayIn { context: playlist, uris, track, here: self.remote.is_none() });
    }

    fn announce_track(&self) {
        if !self.prefs.notify_track_change || self.window_active {
            return;
        }
        if let Some(item) = self.playback.item.as_ref().filter(|i| !i.name().is_empty()) {
            crate::system::toast(item.name().to_owned(), item.artists());
        }
    }

    fn apply_remote(&mut self, r: Option<Remote>) {
        let r = r.filter(|r| !self.playback.is_this_device(&r.device));
        let was = self.remote.is_some();
        if let Some(r) = &r {
            let p = &mut self.playback;
            let changed = p.item.as_ref().map(|i| &i.uri) != r.item.as_ref().map(|i| &i.uri);
            p.status = r.status;
            p.item = r.item.clone();
            if p.context.as_ref().map(|c| &c.uri) != r.context.as_ref().map(|c| &c.uri) {
                p.context = r.context.clone();
            }
            p.position = Position { timestamp_ms: now_ms(), ..r.position };
            p.shuffle = r.options.shuffle;
            p.repeat = r.options.repeat;
            p.upcoming.clear();
            if let Some(v) = r.volume
                && !self.volume_asked.is_some_and(|t| t.elapsed() < VOLUME_ECHOES)
            {
                p.volume = v;
            }
            if changed {
                p.saved = None;
                if let Some(uri) = p.uri().map(str::to_owned) {
                    self.check_saved(uri);
                }
                self.announce_track();
            }
            self.sync_queue();
        } else if was {
            self.send([Command::GetState]);
        }
        self.remote = r;
    }

    pub fn cover(&mut self, url: Option<&str>) -> Option<Arc<Image>> {
        let url = url?;
        if let Some(i) = self.covers.get(url, Instant::now()) {
            return Some(i);
        }
        if self.covers.request(url) {
            self.request(Request::Cover(url.to_owned()));
        }
        None
    }

    fn sweep_covers(&mut self, now: Instant, cx: &mut Context<Self>) {
        let images = self.covers.sweep(now);
        let Some(window) = cx.windows().first().copied() else { return };
        let _ = window.update(cx, |_, window, cx| {
            for image in images {
                if let Some(picture) = image.clone().get_render_image(window, cx) {
                    cx.drop_image(picture, Some(window));
                }
                image.remove_asset(cx);
            }
        });
    }

    fn start_sweeping(&mut self, cx: &mut Context<Self>) {
        self.sweeper.get_or_insert_with(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(COVER_SWEEP).await;
                    if this.update(cx, |m, cx| m.sweep_covers(Instant::now(), cx)).is_err() {
                        break;
                    }
                }
            })
        });
    }

    pub fn signed_in(&self) -> bool {
        self.playback.signed_in == Some(true)
    }

    pub fn navigate(&mut self, route: Route) {
        if self.history.push(route) {
            self.load_current();
        }
    }

    pub fn load_current(&mut self) {
        self.fx_changed();
        let route = self.history.current().clone();
        match &route {
            Route::Home => self.request(Request::LoadHome),
            Route::Search(_) | Route::Settings | Route::Dj => {}
            Route::Profile => {
                self.profile_error = None;
                self.request(Request::LoadProfile);
            }
            r => {
                self.load_page(r);
                if !matches!(r, Route::Liked)
                    && let Some(uri) = self.pages.get(r).map(|p| p.header.uri.clone())
                {
                    self.check_saved(uri);
                }
            }
        }
    }

    pub fn load_page(&mut self, route: &Route) {
        self.page_errors.remove(route);
        if !self.pages.get(route).is_some_and(|p| p.complete) || matches!(route, Route::Liked | Route::Playlist(_)) {
            self.request(Request::LoadPage(route.clone()));
        }
    }

    pub fn is_saved(&self, uri: &str) -> bool {
        let listed = || self.pages.get(&Route::Liked).is_some_and(|p| p.has_track(uri));
        self.saved.get(uri).copied().unwrap_or_else(listed)
    }

    pub fn toggle_saved(&mut self, uri: String) {
        let now = !self.is_saved(&uri);
        self.saved.insert(uri.clone(), now);
        if self.playback.uri() == Some(uri.as_str()) {
            self.playback.saved = Some(now);
        }
        if now {
            let seen = || self.pages.values().flat_map(|p| &p.tracks).find(|t| t.uri == uri).cloned();
            let track = self.unliked.remove(&uri).map(|(_, t)| t).or_else(seen);
            if let (Some(t), Some(page)) = (track, self.pages.get_mut(&Route::Liked))
                && !page.has_track(&uri)
            {
                page.put_track(0, t);
            }
        } else {
            self.list_liked(&uri, false);
        }
        self.request(Request::SetSaved(uri, now));
    }

    fn list_liked(&mut self, uri: &str, saved: bool) {
        if !saved {
            let gone = self.drop_track(&Route::Liked, uri);
            self.unliked.extend(gone.map(|gone| (uri.to_owned(), gone)));
        } else if let (Some((at, track)), Some(page)) = (self.unliked.remove(uri), self.pages.get_mut(&Route::Liked)) {
            page.put_track(at, track);
        }
    }

    fn drop_track(&mut self, route: &Route, uri: &str) -> Option<(usize, Track)> {
        let (at, track) = self.pages.get_mut(route)?.remove_track(uri)?;
        if self.history.current() == route {
            self.gone.push((route.clone(), at, track.clone()));
        }
        Some((at, track))
    }

    pub fn start_update(&mut self) {
        let Some(found) = self.update.as_ref().filter(|_| self.updating.is_none()) else { return };
        match found.installer.clone() {
            Some(installer) => {
                self.request(Request::InstallUpdate(installer));
                self.updating = Some(0.);
            }
            None => self.request(Request::OpenUpdate),
        }
    }

    pub fn toggle_mute(&mut self) -> Command {
        let v = match self.unmute_to.take() {
            Some(v) if self.playback.volume == 0 => v,
            _ => {
                self.unmute_to = Some(self.playback.volume.max(1));
                0
            }
        };
        self.playback.volume = v;
        self.volume_asked = Some(Instant::now());
        Command::SetVolume { volume: v }
    }

    pub fn set_volume(&mut self, volume: u8, settled: bool) {
        let changed = std::mem::replace(&mut self.playback.volume, volume) != volume;
        self.unmute_to = None;
        self.volume_asked = Some(Instant::now());
        if if self.remote.is_some() { settled } else { changed } {
            self.send([Command::SetVolume { volume }]);
        }
    }

    pub fn remember_search(&mut self, q: &str) {
        self.prefs.remember_search(q);
        self.prefs.save();
    }

    pub fn forget_search(&mut self, q: &str) {
        self.prefs.forget_search(q);
        self.prefs.save();
    }

    pub fn toggle_pin(&mut self, uri: &str) {
        self.prefs.toggle_pin(uri);
        self.prefs.save();
    }

    pub fn toggle_devices(&mut self) {
        if self.devices_open {
            self.close_devices();
            return;
        }
        self.close_fx();
        self.devices_open = true;
        self.open_side_for_sheet();
        self.request(Request::LoadDevices);
    }

    pub fn dismiss_at(&mut self, at: gpui::Point<gpui::Pixels>) {
        self.dismissed = Some((at, std::time::Instant::now()));
    }

    pub fn just_dismissed(&mut self, click: &gpui::ClickEvent) -> bool {
        let Some((at, when)) = self.dismissed.take() else { return false };
        when.elapsed() < Duration::from_secs(5) && matches!(click, gpui::ClickEvent::Mouse(e) if e.down.position == at)
    }

    pub fn close_devices(&mut self) {
        self.devices_open = false;
        self.close_side_for_sheet();
    }

    fn open_side_for_sheet(&mut self) {
        if !self.side_open {
            self.side_open = true;
            self.side_for_sheet = true;
        }
    }

    fn close_side_for_sheet(&mut self) {
        if std::mem::take(&mut self.side_for_sheet) {
            self.side_open = false;
        }
    }

    pub fn close_side(&mut self) {
        self.close_fx();
        self.side_open = false;
        self.devices_open = false;
        self.side_for_sheet = false;
    }

    pub fn show_side(&mut self, tab: SideTab) {
        self.side_for_sheet = false;
        if self.side_open && self.side_tab == tab {
            self.side_open = false;
        } else {
            self.side_open = true;
            self.side_tab = tab;
            if tab == SideTab::Recent {
                self.request(Request::LoadHome);
            }
        }
    }

    pub fn plays_from(&self, list: &str) -> bool {
        self.dj.is_none() && self.playback.plays_from(list)
    }

    pub fn context_name(&self) -> Option<String> {
        let c = self.playback.context.as_ref()?;
        if !c.name().is_empty() {
            return Some(c.name().to_owned());
        }
        let lib = self.library.as_ref();
        let from_lib = lib.and_then(|l| l.playlists.iter().chain(&l.albums).chain(&l.artists).find(|x| x.uri == c.uri));
        let from_page = self.pages.values().find(|p| p.header.uri == c.uri).map(|p| p.header.title.clone());
        from_lib.map(|x| x.name.clone()).or(from_page)
    }

    pub fn my_playlists(&self) -> Vec<Card> {
        let me = self.me.as_ref().map(|m| m.id.as_str());
        self.library
            .as_ref()
            .map(|l| l.playlists.iter().filter(|c| c.owner_id.as_deref() == me && me.is_some()).cloned().collect())
            .unwrap_or_default()
    }

    pub fn is_mine(&self, owner_id: Option<&str>) -> bool {
        owner_id.is_some() && self.me.as_ref().map(|m| m.id.as_str()) == owner_id
    }

    pub fn rename_playlist(&mut self, uri: &str, name: Option<&str>, description: Option<&str>) {
        if let Some(n) = name {
            for c in self.library.iter_mut().flat_map(|l| l.playlists.iter_mut()).filter(|c| c.uri == uri) {
                c.name = n.to_owned();
            }
        }
        for p in self.pages.values_mut().filter(|p| p.header.uri == uri) {
            if let Some(n) = name {
                p.header.title = n.to_owned();
            }
            if let Some(d) = description {
                p.header.description = d.to_owned();
            }
        }
    }

    pub fn set_public(&mut self, uri: &str, public: bool) {
        for c in self.library.iter_mut().flat_map(|l| l.playlists.iter_mut()).filter(|c| c.uri == uri) {
            c.public = Some(public);
        }
        let changes = crate::web_api::library::PlaylistChanges { public: Some(public), ..Default::default() };
        self.request(Request::UpdatePlaylist(uri.to_owned(), changes));
    }

    pub fn delete_playlist(&mut self, uri: &str) {
        if let Some(l) = self.library.as_mut() {
            if uri.starts_with(PENDING_PLAYLIST) {
                if let Some(c) = l.playlists.iter().find(|c| c.uri == uri) {
                    self.cancelled.insert(c.name.clone());
                }
                l.playlists.retain(|c| c.uri != uri);
                return;
            }
            l.playlists.retain(|c| c.uri != uri);
        }
        self.deleting.insert(uri.to_owned());
        if Route::from_uri(uri).as_ref() == Some(self.history.current()) {
            self.go_to = Some(Route::Home);
        }
        self.request(Request::DeletePlaylist(uri.to_owned()));
    }

    pub fn next_playlist_name(&self) -> String {
        format!("My Playlist #{}", self.my_playlists().len() + 1)
    }

    fn ask_members(&mut self) {
        let wanted: Vec<(String, String)> = self
            .my_playlists()
            .into_iter()
            .filter_map(|c| Some((c.uri, c.snapshot?)))
            .filter(|(uri, snap)| self.members.get(uri).is_none_or(|(known, _)| known != snap))
            .collect();
        if wanted.is_empty() {
            return;
        }
        for (uri, snap) in &wanted {
            let set = self.members.remove(uri).map(|(_, s)| s).unwrap_or_default();
            self.members.insert(uri.clone(), (snap.clone(), set));
        }
        self.request(Request::Members(wanted));
    }

    fn members_arrived(&mut self, playlist: String, uris: Vec<String>) {
        if let Some(entry) = self.members.get_mut(&playlist) {
            entry.1 = uris.into_iter().collect();
        }
    }

    pub fn in_playlist(&self, playlist: &str, track: &str) -> bool {
        self.in_playlist.contains(&(playlist.to_owned(), track.to_owned()))
            || self.members.get(playlist).is_some_and(|(_, s)| s.contains(track))
            || Route::from_uri(playlist)
                .and_then(|r| self.pages.get(&r))
                .is_some_and(|p| p.has_track(track))
    }

    pub fn toggle_in_playlist(&mut self, playlist: &str, name: &str, track: &str) {
        let key = (playlist.to_owned(), track.to_owned());
        if self.in_playlist(playlist, track) {
            self.in_playlist.remove(&key);
            if let Some((_, s)) = self.members.get_mut(playlist) {
                s.remove(track);
            }
            if let Some(route) = Route::from_uri(playlist) {
                self.drop_track(&route, track);
            }
            self.request(Request::RemoveFromPlaylist { playlist: key.0, uris: vec![key.1] });
        } else {
            self.in_playlist.insert(key.clone());
            self.request(Request::AddToPlaylist { playlist: key.0, name: name.to_owned(), uris: vec![key.1] });
        }
    }

    pub fn create_playlist(&mut self, uris: Vec<String>) {
        let name = self.next_playlist_name();
        self.pending_seq += 1;
        if let (Some(lib), Some(me)) = (self.library.as_mut(), self.me.as_ref()) {
            lib.playlists.insert(
                0,
                Card {
                    uri: format!("{PENDING_PLAYLIST}{}", self.pending_seq),
                    name: name.clone(),
                    subtitle: format!("Playlist · {}", me.name),
                    owner_id: Some(me.id.clone()),
                    ..Card::default()
                },
            );
        }
        self.request(Request::CreatePlaylist { name, uris });
    }

    pub fn remove_from_playlist(&mut self, route: &Route, uri: &str) {
        let Some(playlist) = self.pages.get(route).map(|p| p.header.uri.clone()) else { return };
        self.drop_track(route, uri);
        self.request(Request::RemoveFromPlaylist { playlist, uris: vec![uri.to_owned()] });
    }

    pub fn handle(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::Player(Update::Event(ev)) => {
                let volume = self.playback.volume;
                let tells_volume = matches!(ev, Event::PlaybackState(_) | Event::VolumeChanged { .. });
                self.resume_after_restart(&ev);
                let changed = self.playback.apply(ev);
                self.seek_after_restart();
                if tells_volume && self.dj.is_none() && self.volume_asked.is_some_and(|t| t.elapsed() < VOLUME_ECHOES) {
                    self.playback.volume = volume;
                } else if tells_volume {
                    self.player_volume_is(volume);
                }
                self.sync_queue();
                if changed {
                    self.announce_track();
                    if self.signed_in()
                        && let Some(uri) = self.playback.uri()
                    {
                        self.check_saved(uri.to_owned());
                    }
                }
            }
            Msg::Player(Update::Health(h)) => self.playback.health = h,
            Msg::Update(found) => {
                if self.prefs.update_told.as_ref() != Some(&found.version) {
                    crate::system::toast(format!("Rustify {} is out", found.version), "Press Update at the top of Rustify".into());
                    self.prefs.update_told = Some(found.version.clone());
                    self.prefs.save();
                }
                self.update = Some(found);
            }
            Msg::UpdateProgress(done) => self.updating = self.updating.map(|_| done),
            Msg::UpdateStarted(Ok(())) => cx.quit(),
            Msg::UpdateStarted(Err(why)) => {
                self.updating = None;
                self.handle(Msg::Notice(format!("Could not update Rustify. {why}")), cx);
            }
            Msg::Player(Update::PairingEnded) => self.playback.pairing_ended = true,
            Msg::Cover(url, bytes) => {
                let format = image_format(&bytes);
                self.covers.put(url, Arc::new(Image::from_bytes(format, bytes)), Instant::now());
                self.start_sweeping(cx);
            }
            Msg::Auth { signed_in, error } => {
                let was = self.signed_in();
                self.playback.signed_in = Some(signed_in);
                self.playback.auth_error = error;
                self.setup.signing_in = false;
                if was && !signed_in {
                    self.me = None;
                    self.library = None;
                    self.home = None;
                    self.profile = None;
                    self.pages.clear();
                    self.saved.clear();
                    self.search = None;
                }
                if signed_in && !was {
                    self.request(Request::LoadLibrary);
                    self.load_current();
                    if let Some(uri) = self.playback.uri() {
                        self.check_saved(uri.to_owned());
                    }
                }
            }
            Msg::Saved(uri, saved) => {
                if self.playback.uri() == Some(uri.as_str()) {
                    self.playback.saved = Some(saved);
                }
                self.list_liked(&uri, saved);
                self.saved.insert(uri, saved);
            }
            Msg::Me(me) => {
                self.me = Some(me);
                self.ask_members();
            }
            Msg::Library(l) => {
                self.library = Some(merge_library(self.library.as_ref(), l, &mut self.deleting));
                self.ask_members();
            }
            Msg::Members(playlist, uris) => self.members_arrived(playlist, uris),
            Msg::DeleteFailed(uri) => {
                self.deleting.remove(&uri);
            }
            Msg::Page(route, mut data) => {
                if matches!(route, Route::Liked) {
                    hide_unliked(&mut data, &mut self.unliked);
                }
                if !matches!(route, Route::Liked) && self.history.current() == &route && !self.saved.contains_key(&data.header.uri) {
                    self.check_saved(data.header.uri.clone());
                }
                self.pages.insert(route, data);
            }
            Msg::PageFailed(route, e) => {
                self.page_errors.insert(route, e);
            }
            Msg::Home(h) => {
                self.home = Some(h);
                self.home_error = None;
            }
            Msg::HomeFailed(e) => self.home_error = Some(e),
            Msg::Profile(p) => {
                self.profile = Some(p);
                self.profile_error = None;
            }
            Msg::ProfileFailed(e) => self.profile_error = Some(e),
            Msg::Created { uri, name, added } => {
                if self.cancelled.remove(&name) {
                    self.deleting.insert(uri.clone());
                    self.request(Request::DeletePlaylist(uri));
                    return;
                }
                if let Some(c) = self
                    .library
                    .as_mut()
                    .and_then(|l| l.playlists.iter_mut().find(|c| c.uri.starts_with(PENDING_PLAYLIST) && c.name == name))
                {
                    c.uri = uri.clone();
                }
                if added.is_empty() {
                    self.go_to = Route::from_uri(&uri);
                }
                for t in added {
                    self.in_playlist.insert((uri.clone(), t));
                }
            }
            Msg::Devices(d) => {
                self.devices = d;
                self.devices_error = None;
            }
            Msg::DevicesFailed(e) => self.devices_error = Some(e),
            Msg::Remote(r) => self.apply_remote(r),
            Msg::Jam(jam) => self.jam_arrived(jam),
            Msg::JamFailed(e) => {
                self.jam_signing_in = false;
                match self.jam {
                    Some(_) => self.jam_error = Some(e),
                    None => self.show_notice(format!("Jam: {e}"), cx),
                }
            }
            Msg::JamSignIn => self.jam_signing_in = true,
            Msg::JamOffer(token, host) => self.jam_offered(token, host),
            Msg::Radio(track, playlist) => self.radio_arrived(track, playlist),
            Msg::Search(q, r) => self.search = Some((q, r)),
            Msg::Song(uri, track) => self.set_song_named(&uri, &track),
            Msg::Notice(text) => self.show_notice(text, cx),
            msg @ (Msg::InstallProgress(_) | Msg::PlayerInstalled(_) | Msg::KeySaved(_)) => self.setup_message(msg),
        }
        cx.notify();
    }

    pub fn show_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text);
        self.notice_seq += 1;
        let seq = self.notice_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |m, cx| {
                if m.notice_seq == seq {
                    m.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

pub fn icon(name: &str, size: f32, color: Rgba) -> impl IntoElement {
    svg().path(format!("icons/{name}.svg")).size(px(size)).flex_none().text_color(color)
}

pub fn art(image: Option<Arc<Image>>, size: Pixels, radius: Pixels) -> AnyElement {
    use gpui::StyledImage;
    let frame = div().size(size).flex_none().rounded(radius).bg(theme::raised());
    match image {
        Some(i) => frame.child(img(i).size_full().rounded(radius).object_fit(gpui::ObjectFit::Cover)).into_any_element(),
        None => frame.into_any_element(),
    }
}

pub fn label(text: impl Into<gpui::SharedString>, size: f32, weight: gpui::FontWeight, color: Rgba) -> Div {
    div().text_size(px(size)).font_weight(weight).text_color(color).child(text.into())
}

pub struct Tip(gpui::SharedString);

impl gpui::Render for Tip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px(px(8.)).py(px(4.)).rounded(px(6.)).bg(theme::selected()).child(label(self.0.clone(), 12., gpui::FontWeight::SEMIBOLD, theme::text()))
    }
}

pub fn tip(text: &'static str) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
    move |_, cx| gpui::AppContext::new(cx, |_| Tip(text.into())).into()
}

pub fn keycap(text: impl Into<gpui::SharedString>) -> Div {
    div()
        .flex_none()
        .h(px(20.))
        .px(px(6.))
        .pb(px(2.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .bg(gpui::rgba(0xffffff14))
        .child(label(text.into(), 11., gpui::FontWeight::SEMIBOLD, theme::text_2()))
}

pub fn switch(id: impl Into<gpui::ElementId>, on: bool) -> gpui::Stateful<Div> {
    use gpui::prelude::*;
    let knob = div().size(px(16.)).rounded_full().bg(if on { theme::on_accent() } else { theme::text_2() });
    div()
        .id(id)
        .w(px(40.))
        .h(px(22.))
        .px(px(3.))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .bg(if on { theme::accent() } else { theme::track() })
        .cursor_pointer()
        .child(knob)
}

#[derive(Default)]
pub struct Popover {
    pub open: bool,
    closed_by_press: bool,
}

impl Popover {
    pub fn dismiss(&mut self) {
        if self.open {
            self.open = false;
            self.closed_by_press = true;
        }
    }

    pub fn press(&mut self) -> bool {
        if std::mem::take(&mut self.closed_by_press) {
            return false;
        }
        self.open = !self.open;
        self.open
    }

    pub fn frame(&mut self) {
        self.closed_by_press = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{Entity, Status};

    fn lib(uris: &[&str]) -> Library {
        Library { playlists: uris.iter().map(|u| Card { uri: (*u).into(), ..Default::default() }).collect(), ..Default::default() }
    }

    fn uris(l: &Library) -> Vec<&str> {
        l.playlists.iter().map(|c| c.uri.as_str()).collect()
    }

    #[test]
    fn songs_already_in_an_unopened_playlist_are_known() {
        let (tx, rx) = async_channel::unbounded();
        let mut m = Model::new(tx);
        m.me = Some(Me { id: "me".into(), ..Default::default() });
        let card = |uri: &str, owner: &str, snap: &str| Card {
            uri: uri.into(),
            owner_id: Some(owner.into()),
            snapshot: Some(snap.into()),
            ..Default::default()
        };
        m.library = Some(Library { playlists: vec![card("p:mine", "me", "s1"), card("p:other", "x", "s1")], ..Default::default() });
        let asked = || -> Vec<Vec<(String, String)>> {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter_map(|r| match r {
                    Request::Members(v) => Some(v),
                    _ => None,
                })
                .collect()
        };
        m.ask_members();
        assert_eq!(asked(), [vec![("p:mine".to_owned(), "s1".to_owned())]]);
        m.ask_members();
        assert!(asked().is_empty());
        m.members_arrived("p:mine".into(), vec!["t:a".into()]);
        assert!(m.in_playlist("p:mine", "t:a"));
        assert!(!m.in_playlist("p:mine", "t:b"));
        m.toggle_in_playlist("p:mine", "Mine", "t:a");
        assert!(!m.in_playlist("p:mine", "t:a"));
    }

    #[test]
    fn a_list_stays_the_one_that_plays_while_it_is_paused() {
        let (tx, rx) = async_channel::unbounded();
        let mut m = Model::new(tx);
        m.playback.is_active = true;
        m.playback.status = Status::Playing;
        m.playback.context = Some(Entity::named("spotify:playlist:p", "P"));
        assert!(m.plays_from("spotify:playlist:p") && m.playback.playing());
        assert!(!m.plays_from("spotify:playlist:q"));
        m.toggle_play();
        assert!(matches!(rx.try_recv(), Ok(Request::Player(Command::Pause))));
        assert!(m.plays_from("spotify:playlist:p") && !m.playback.playing(), "a paused list goes on where it was");
        m.toggle_play();
        assert!(matches!(rx.try_recv(), Ok(Request::Player(Command::Play { uri: None }))));
    }

    #[test]
    fn a_list_played_on_another_device_replaces_the_one_before() {
        let (tx, _rx) = async_channel::unbounded();
        let mut m = Model::new(tx);
        let on_phone = |context: Option<Entity>| Remote {
            device: "Phone".into(),
            status: Status::Playing,
            item: None,
            context,
            position: Position::default(),
            volume: None,
            options: Default::default(),
        };
        m.playback.context = Some(Entity::named("spotify:playlist:p", "P"));
        m.apply_remote(Some(on_phone(Some(Entity::named("spotify:playlist:p", "")))));
        assert_eq!(m.context_name().as_deref(), Some("P"), "the name stays when only the device changed");
        m.apply_remote(Some(on_phone(Some(Entity::named("spotify:playlist:q", "")))));
        assert!(m.plays_from("spotify:playlist:q") && !m.plays_from("spotify:playlist:p"));
        m.apply_remote(Some(on_phone(None)));
        assert!(!m.plays_from("spotify:playlist:q"));
    }

    fn songs_page(uris: &[&str], meta: &str, complete: bool) -> PageData {
        let mut page = PageData { complete, ..Default::default() };
        page.header.meta = meta.into();
        page.tracks = uris.iter().map(|u| Track { uri: (*u).into(), ..Default::default() }).collect();
        page
    }

    #[test]
    fn removing_and_putting_back_a_song_keeps_the_count_right() {
        let mut page = songs_page(&["a", "b", "c", "b"], "someone · 4 songs", true);
        assert!(page.remove_track("x").is_none());
        assert_eq!(page.header.meta, "someone · 4 songs");
        let (at, track) = page.remove_track("b").unwrap();
        assert_eq!((at, page.tracks.len(), page.header.meta.as_str()), (1, 2, "someone · 2 songs"));
        page.put_track(at, track);
        assert_eq!((page.tracks[1].uri.as_str(), page.header.meta.as_str()), ("b", "someone · 3 songs"));
        let mut liked = songs_page(&["a"], "3963 songs", false);
        liked.remove_track("a");
        assert_eq!(liked.header.meta, "3962 songs");
    }

    #[test]
    fn an_old_list_does_not_bring_back_an_unliked_song() {
        let mut unliked = HashMap::from([("b".to_owned(), (1, Track::default()))]);
        for (uris, meta, complete, left, hidden) in [
            (&["a"][..], "2 songs", false, "2 songs", 1),
            (&["a", "b"][..], "2 songs", true, "1 song", 1),
            (&["a"][..], "1 song", true, "1 song", 0),
        ] {
            let mut page = songs_page(uris, meta, complete);
            hide_unliked(&mut page, &mut unliked);
            assert_eq!((page.tracks.len(), page.header.meta.as_str(), unliked.len()), (1, left, hidden));
        }
    }

    #[test]
    fn reload_keeps_pending_rows_and_hides_deleting_ones() {
        let pending = format!("{PENDING_PLAYLIST}1");
        let old = lib(&[&pending, "spotify:playlist:a"]);
        let mut deleting = HashSet::from(["spotify:playlist:b".to_owned(), "spotify:playlist:gone".to_owned()]);
        let merged = merge_library(Some(&old), lib(&["spotify:playlist:a", "spotify:playlist:b"]), &mut deleting);
        assert_eq!(uris(&merged), [pending.as_str(), "spotify:playlist:a"]);
        assert_eq!(deleting, HashSet::from(["spotify:playlist:b".to_owned()]));
        let merged = merge_library(Some(&merged), lib(&["spotify:playlist:a"]), &mut deleting);
        assert!(deleting.is_empty());
        assert_eq!(uris(&merged), [pending.as_str(), "spotify:playlist:a"]);
        assert_eq!(uris(&merge_library(None, lib(&["spotify:playlist:a"]), &mut deleting)), ["spotify:playlist:a"]);
    }

    #[test]
    fn pending_rows_have_no_route() {
        assert!(Route::from_uri(&format!("{PENDING_PLAYLIST}3")).is_none());
    }

    #[test]
    fn popover_button_press_while_open_closes_it_once() {
        let mut p = Popover::default();
        assert!(p.press());
        p.dismiss();
        assert!(!p.press());
        assert!(!p.open);
        p.frame();
        assert!(p.press());
        p.dismiss();
        p.frame();
        assert!(p.press());
    }

    fn picture(n: usize) -> Vec<u8> {
        let shade = |v: usize| (v % 251) as u8;
        let pixels = image::RgbImage::from_fn(32, 32, |x, y| image::Rgb([shade(x as usize + n), shade(y as usize + n / 251), shade(n)]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        pixels.write_to(&mut bytes, image::ImageFormat::Jpeg).unwrap();
        bytes.into_inner()
    }

    #[gpui::test]
    fn idle_covers_are_released_and_shown_ones_stay(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        const COUNT: usize = 420;
        let (tx, _rx) = async_channel::unbounded();
        let model = cx.new(|_| Model::new(tx));
        let cx = cx.add_empty_window();
        let start = Instant::now();
        let url = |n: usize| format!("cover-{n}");
        let images: Vec<Arc<Image>> = (0..COUNT).map(|n| Arc::new(Image::from_bytes(ImageFormat::Jpeg, picture(n)))).collect();
        model.update(cx, |m, _| {
            m.covers.new_frame();
            for (n, image) in images.iter().enumerate() {
                let at = start + Duration::from_millis(n as u64);
                m.covers.put(url(n), image.clone(), at);
                m.covers.get(&url(n), at);
            }
        });
        cx.update(|window, cx| {
            for image in &images {
                image.clone().get_render_image(window, cx);
            }
        });
        cx.run_until_parked();
        cx.update(|window, cx| assert!(images.iter().all(|i| i.clone().get_render_image(window, cx).is_some())));
        model.update(cx, |m, cx| {
            m.covers.new_frame();
            m.covers.get(&url(0), start);
            m.sweep_covers(start + Duration::from_secs(120), cx);
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert!(images[0].is_asset_cached(cx), "the cover on screen keeps its picture");
            assert!(images[1..].iter().all(|i| !i.is_asset_cached(cx)), "every idle cover is released");
        });
        model.update(cx, |m, _| {
            let held = (0..COUNT).filter(|&n| m.covers.get(&url(n), start).is_some()).count();
            assert_eq!(held, 400, "older bytes are dropped");
            assert!(m.covers.request(&url(1)), "a dropped cover can be asked for again");
        });
    }

    #[test]
    fn image_format_from_magic_bytes() {
        assert!(matches!(image_format(b"\x89PNG\r\n"), ImageFormat::Png));
        assert!(matches!(image_format(b"RIFF\0\0\0\0WEBPVP8"), ImageFormat::Webp));
        assert!(matches!(image_format(&[0xff, 0xd8, 0xff]), ImageFormat::Jpeg));
    }
}
