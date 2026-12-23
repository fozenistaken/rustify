use std::time::{Duration, Instant};

use gpui::Context;

use super::{Model, now_ms};
use crate::effects::{self, booth::{Booth, REWIND_MS, View, Want}};
use crate::nav::Route;
use crate::player::{Command, Entity, Health};
use crate::queue::Held;
use crate::web_api::library::Track;

const LEAST_VOLUME: u8 = 10;
const GIVE_UP: Duration = Duration::from_secs(3);

type Load = Box<dyn FnOnce(&mut Model)>;

pub struct Dj {
    pub songs: [Option<Held>; 2],
    pub crate_songs: Vec<Held>,
    load: Option<Load>,
    passing: bool,
    pub(super) sent: Option<Instant>,
    pub(super) start: Option<f32>,
    pub(super) failed: bool,
    stale: Option<String>,
    later: Option<(Instant, Held)>,
    fed: usize,
    places: [Option<Place>; 2],
    coming_back: Option<Place>,
    left_the_playlist: bool,
    player_volume: u8,
    closing: Option<Instant>,
}

#[derive(Clone)]
struct Place {
    uri: String,
    ms: f64,
    first: bool,
}

impl Dj {
    pub(super) fn new_list(&mut self) {
        self.crate_songs.clear();
        self.left_the_playlist = false;
    }

    fn keep_place(&mut self, now: Option<Place>) {
        if self.coming_back.is_none() {
            let unheard = self.songs[self.fed].as_ref().map(|s| Place { uri: s.uri.clone(), ms: 0., first: false });
            self.places[self.fed] = if self.sent.is_some() { unheard } else { now };
        }
        (self.fed, self.coming_back) = (view().map_or(0, |v| v.live), None);
    }

    pub fn mixing(&self) -> bool {
        self.closing.is_none()
    }
}

pub(super) fn held(item: &Entity) -> Held {
    Held { uri: item.uri.clone(), name: item.name().to_owned(), artists: item.artists(), cover: item.cover("default").map(str::to_owned) }
}

pub(super) fn free_deck() -> usize {
    view().map_or(0, |v| v.free())
}

pub(super) fn view() -> Option<View> {
    effects::booth(|b| b.view())
}

impl Model {
    pub fn dj_ready(&self) -> bool {
        effects::AVAILABLE && self.prefs.dj && self.remote.is_none() && !self.jam_live()
    }

    pub fn open_dj(&mut self) {
        if !self.dj_ready() || self.dj.as_ref().is_some_and(|d| !d.mixing()) {
            return;
        }
        if self.dj.is_none() {
            let (volume, playing) = (self.playback.volume, self.playback.playing());
            let player_volume = if volume == 0 { LEAST_VOLUME } else { volume };
            let mut booth = Booth::new(playing, volume);
            booth.player_volume(player_volume);
            booth.prefer(self.prefs.loop_beats(), self.prefs.dj_match);
            if self.playback.item.is_none() {
                booth.take_want();
            }
            effects::open_booth(Some(booth));
            if player_volume != volume {
                self.send_raw([Command::SetVolume { volume: player_volume }]);
            }
            self.close_devices();
            self.close_fx();
            self.close_pull();
            self.dj = Some(Dj {
                songs: [self.playback.item.as_ref().map(held), None],
                crate_songs: Vec::new(),
                load: None,
                passing: false,
                sent: None,
                start: None,
                failed: false,
                stale: None,
                later: None,
                fed: 0,
                places: [None, None],
                coming_back: None,
                left_the_playlist: false,
                player_volume,
                closing: None,
            });
            self.fill_crate();
            self.fx_changed();
        }
        self.go_to = Some(Route::Dj);
    }

    pub fn close_dj(&mut self) {
        if let Some(dj) = &mut self.dj
            && dj.closing.is_none()
        {
            dj.closing = Some(Instant::now());
            effects::booth(Booth::close);
            self.leave_dj();
        }
    }

    pub fn toggle_dj(&mut self) {
        if self.dj.is_some() && *self.history.current() == Route::Dj { self.close_dj() } else { self.open_dj() }
    }

    fn leave_dj(&mut self) {
        if *self.history.current() == Route::Dj {
            self.go_to = Some(self.history.previous().cloned().unwrap_or(Route::Home));
        }
    }

    fn fill_crate(&mut self) {
        if let Some(dj) = self.dj.as_mut().filter(|d| d.crate_songs.is_empty()) {
            let on_deck = |s: &Held| dj.songs.iter().flatten().any(|d| d.uri == s.uri);
            dj.crate_songs = self.playback.upcoming.iter().map(|q| held(&q.item)).filter(|s| !on_deck(s)).collect();
        }
    }

    pub(super) fn dj_queue(&self) -> impl Iterator<Item = &Held> {
        self.held.items().iter().chain(self.dj.iter().flat_map(|d| &d.crate_songs))
    }

    pub fn end_dj(&mut self) {
        self.leave_sets();
        effects::open_booth(None);
        let Some(dj) = self.dj.take() else { return };
        if dj.left_the_playlist {
            dj.crate_songs.iter().for_each(|s| self.held.push(s.clone()));
        }
        if self.remote.is_none() && dj.player_volume != self.playback.volume {
            self.send_raw([Command::SetVolume { volume: self.playback.volume }]);
        }
        self.leave_dj();
        self.fx_changed();
    }

    pub(super) fn dj_waits(&self) -> bool {
        self.dj.as_ref().is_some_and(|d| !d.passing)
    }

    pub(super) fn dj_takes(&mut self, song: Option<Held>, load: impl FnOnce(&mut Model) + 'static) {
        self.dj_load(free_deck(), song, Box::new(load));
    }

    pub(super) fn dj_load(&mut self, deck: usize, song: Option<Held>, load: Load) {
        if self.dj.is_none() {
            return;
        }
        self.touch_decks();
        self.put_on(deck, song, load);
        if *self.history.current() != Route::Dj {
            self.go_to = Some(Route::Dj);
        }
    }

    pub(super) fn put_on(&mut self, deck: usize, song: Option<Held>, load: Load) {
        let Some(dj) = &mut self.dj else { return };
        dj.songs[deck] = song;
        dj.stale = self.playback.item.as_ref().map(|i| i.uri.clone());
        (dj.load, dj.later, dj.start, dj.failed) = (Some(load), None, None, false);
        effects::booth(|b| b.cue(deck, false));
    }

    pub(super) fn load_song(&mut self, song: Held, deck: Option<usize>) {
        let load = self.how_to_load(&song);
        self.dj_load(deck.unwrap_or_else(free_deck), Some(song), load);
    }

    pub(super) fn how_to_load(&mut self, song: &Held) -> Load {
        self.dj.iter_mut().for_each(|d| d.crate_songs.retain(|s| s.uri != song.uri));
        let uri = song.uri.clone();
        Box::new(move |m| {
            if let Some(index) = m.held.items().iter().position(|h| h.uri == uri) {
                m.held.move_item(index, 0);
                m.jump_held(0);
            } else if let Some(index) = m.playback.upcoming.iter().position(|q| q.item.uri == uri) {
                m.skip_to(index);
            } else {
                m.play_in(None, vec![uri.clone()], uri);
            }
        })
    }

    pub(super) fn load_next(&mut self) {
        let next = self.dj_queue().next().cloned();
        if let Some(song) = next {
            self.load_song(song, None);
        }
    }

    pub(super) fn known_song(&self, uri: &str) -> Option<Held> {
        let found = self.search.iter().flat_map(|(_, r)| &r.tracks);
        let recent = self.home.iter().flat_map(|h| h.recent.iter().map(|r| &r.track));
        let track: &Track = self.pages.values().flat_map(|p| &p.tracks).chain(found).chain(recent).find(|t| t.uri == uri)?;
        Some(track.into())
    }

    pub(super) fn send_raw(&self, cmds: impl IntoIterator<Item = Command>) {
        use crate::backend::Request;
        for c in cmds {
            self.request(if self.remote.is_some() { Request::Remote(c) } else { Request::Player(c) });
        }
    }

    pub fn send(&mut self, cmds: impl IntoIterator<Item = Command>) {
        for c in cmds {
            if self.dj_waits() {
                self.dj_command(c);
            } else {
                self.send_raw([c]);
            }
        }
    }

    fn dj_command(&mut self, c: Command) {
        match c {
            Command::SetVolume { volume } => {
                effects::booth(|b| b.set_volume(volume));
            }
            Command::Seek { position_ms } => {
                self.touch_decks();
                let Some(dj) = &mut self.dj else { return };
                dj.stale = None;
                dj.load = Some(Box::new(move |m| {
                    effects::booth(|b| b.begins_at(b.view().live, position_ms as f32 / 1000.));
                    m.send_raw([c]);
                }));
                effects::booth(|b| {
                    let v = b.view();
                    b.cue(v.live, v.decks[v.live].playing);
                });
            }
            Command::SkipNext if self.next_in_set() => {}
            Command::SkipPrev | Command::SkipNext | Command::Play { uri: Some(_) } => {
                self.dj_takes(None, move |m| m.send_raw([c]));
            }
            _ => self.send_raw([c]),
        }
    }

    pub fn toggle_play(&mut self) {
        if self.dj.is_some() {
            let in_set = self.sets.play.is_some();
            effects::booth(|b| {
                let v = b.view();
                let deck = if in_set { usize::from(v.fade >= 0.5) } else { v.live };
                b.set_play(deck, !v.decks[deck].playing);
            });
            return;
        }
        let playing = !self.playback.playing();
        let cmds = self.playback.set_playing(playing, now_ms());
        self.send_raw(cmds);
    }

    pub fn heard(&self) -> (bool, f64) {
        let position = self.playback.position_at(now_ms());
        match view().filter(|_| self.dj.is_some()) {
            Some(v) => (v.decks[v.live].playing, (position - f64::from(v.decks[v.live].lead) * 1000.).max(0.)),
            None => (self.playback.playing(), position),
        }
    }

    pub(super) fn start_player(&mut self) {
        let cmds = self.playback.set_playing(true, now_ms());
        self.send_raw(cmds);
    }

    pub(super) fn player_volume_is(&mut self, ours: u8) {
        let now = self.playback.volume;
        let Some(dj) = &mut self.dj else { return };
        if now == dj.player_volume {
            self.playback.volume = ours;
            return;
        }
        dj.player_volume = now;
        effects::booth(|b| {
            b.player_volume(now);
            b.set_volume(now);
        });
    }

    fn seek_raw(&mut self, ms: f64) {
        self.playback.position.position_ms = ms;
        self.send_raw([Command::Seek { position_ms: ms as u64 }]);
    }

    pub(super) fn dj_tick(&mut self, cx: &mut Context<Self>) {
        let Some(dj) = &self.dj else { return };
        let lost = dj.closing.is_some_and(|t| t.elapsed() > GIVE_UP);
        if lost || !self.dj_ready() || self.playback.health != Health::Running {
            self.end_dj();
            cx.notify();
            return;
        }
        let want = effects::booth(Booth::take_want).flatten();
        match want {
            Some(Want::Pause) => {
                let cmds = self.playback.set_playing(false, now_ms());
                self.send_raw(cmds);
            }
            Some(Want::Play) if self.dj.as_ref().is_some_and(|d| d.sent.is_none()) => self.start_player(),
            Some(Want::Resume) => {
                let from = self.dj.as_mut().and_then(|d| d.coming_back.take()).map_or_else(|| self.playback.position_at(now_ms()), |p| p.ms);
                self.seek_raw((from - REWIND_MS).max(0.));
                self.start_player();
            }
            Some(Want::Return) => {
                let now = self.place();
                if let Some(d) = &mut self.dj {
                    d.keep_place(now);
                    d.coming_back = d.places[d.fed].clone();
                    d.left_the_playlist = true;
                    self.fetch();
                }
            }
            Some(Want::Load) => {
                let now = self.place();
                self.dj.iter_mut().for_each(|d| d.keep_place(now.clone()));
                let load = self.dj.as_mut().and_then(|d| {
                    (d.passing, d.sent) = (true, Some(Instant::now()));
                    d.load.take()
                });
                if let Some(load) = load {
                    load(self);
                }
                if let Some(d) = &mut self.dj {
                    d.passing = false;
                    let live = view().map_or(0, |v| v.live);
                    if let (Some(from), Some(song)) = (d.start.take(), &d.songs[live]) {
                        let ms = effects::booth(|b| b.comes_from(live, from)).unwrap_or(0.);
                        d.coming_back = Some(Place { uri: song.uri.clone(), ms, first: true });
                    }
                }
            }
            Some(Want::Close { lead_ms, play }) => {
                if self.playback.item.is_some() {
                    let at = self.dj.as_ref().and_then(|d| d.coming_back.as_ref()).map_or_else(|| self.playback.position_at(now_ms()), |p| p.ms);
                    self.seek_raw((at - lead_ms).max(0.));
                }
                self.end_dj();
                if play {
                    self.start_player();
                }
                cx.notify();
                return;
            }
            _ => {}
        }
        let now = self.playback.uri();
        let arrived = |d: &Dj| d.sent.is_some_and(|t| d.stale.as_deref() != now || t.elapsed() > GIVE_UP);
        if self.dj.as_ref().is_some_and(arrived) {
            let asked = |d: &Dj| d.songs[view().map_or(0, |v| v.live)].as_ref().map(|s| s.uri.clone());
            let failed = |d: &Dj| d.stale.is_some() && d.stale.as_deref() == self.playback.uri() && d.stale != asked(d);
            let failed = self.dj.as_ref().is_some_and(failed);
            self.dj.iter_mut().for_each(|d| d.failed = failed);
            match self.dj.as_ref().and_then(|d| d.coming_back.as_ref()) {
                Some(p) if p.first && failed => self.dj.iter_mut().for_each(|d| (d.sent, d.coming_back) = (None, None)),
                Some(p) if !p.first && self.playback.uri() != Some(p.uri.as_str()) => self.fetch(),
                Some(_) => {
                    effects::booth(Booth::fetched);
                    self.dj.iter_mut().for_each(|d| d.sent = None);
                }
                None => {
                    self.start_player();
                    self.dj.iter_mut().for_each(|d| d.sent = None);
                }
            }
        }
        self.fill_crate();
        if want.is_some() | self.name_songs() {
            cx.notify();
        }
    }

    fn place(&self) -> Option<Place> {
        self.playback.uri().map(|uri| Place { uri: uri.to_owned(), ms: self.playback.position_at(now_ms()), first: false })
    }

    fn fetch(&mut self) {
        let Some(dj) = &mut self.dj else { return };
        dj.stale = self.playback.item.as_ref().map(|i| i.uri.clone());
        dj.sent = Some(Instant::now());
        let uri = dj.coming_back.as_ref().map(|p| p.uri.clone());
        self.send_raw([Command::Play { uri }]);
    }

    fn name_songs(&mut self) -> bool {
        let (Some(v), Some(dj), Some(item)) = (view(), &mut self.dj, &self.playback.item) else { return false };
        let deck = &v.decks[v.live];
        if dj.load.is_some() || dj.coming_back.is_some() || deck.loading && dj.stale.as_deref() == Some(&item.uri) {
            return false;
        }
        let now = held(item);
        dj.crate_songs.retain(|s| s.uri != now.uri);
        if dj.songs[v.live].as_ref() == Some(&now) || now.name.is_empty() {
            dj.later = None;
            return false;
        }
        let same = dj.songs[v.live].as_ref().is_none_or(|s| s.uri == now.uri);
        if !same && deck.loading {
            return false;
        }
        if !same && dj.stale.is_none() {
            let (at, _) = dj.later.get_or_insert_with(|| (Instant::now() + Duration::from_secs_f32(deck.lead.max(0.)), now.clone()));
            if Instant::now() < *at {
                return false;
            }
        }
        (dj.later, dj.stale) = (None, None);
        dj.songs[v.live] = Some(now);
        true
    }
}

#[cfg(test)]
pub(super) mod tests {
    pub static BOOTH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    use super::*;
    use crate::backend::Request;
    use crate::backend::Msg;
    use crate::player::soloist::Update;
    use crate::player::{Event, QueueEntry, Status};

    fn entry(uri: &str) -> QueueEntry {
        QueueEntry { uid: String::new(), source: "context".into(), item: Entity { uri: uri.into(), ..Default::default() } }
    }

    fn song(uri: &str) -> Held {
        Held { uri: uri.into(), name: uri.into(), artists: String::new(), cover: None }
    }

    #[gpui::test]
    fn commands_wait_for_the_free_deck_and_the_volume_stays_ours(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        if !effects::AVAILABLE {
            return;
        }
        let _one = BOOTH.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = async_channel::unbounded();
        let model = cx.new(|_| Model::new(tx));
        let sent = || -> Vec<Command> {
            std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|r| if let Request::Player(c) = r { Some(c) } else { None }).collect()
        };
        model.update(cx, |m, cx| {
            m.prefs = Default::default();
            m.open_dj();
            assert!(m.dj.is_none(), "it is off until it is switched on in Settings");
            m.prefs.dj = true;
            m.playback.health = Health::Running;
            m.playback.is_active = true;
            m.playback.status = Status::Playing;
            m.playback.item = Some(Entity { uri: "a".into(), ..Default::default() });
            m.playback.upcoming = vec![entry("b"), entry("c")];
            m.open_dj();
            assert_eq!(m.go_to.take(), Some(Route::Dj));
            assert_eq!(m.dj_queue().map(|s| s.uri.as_str()).collect::<Vec<_>>(), ["b", "c"]);
            m.send([Command::SetVolume { volume: 70 }]);
            assert!(sent().is_empty());
            m.playback.volume = 70;
            let played = m.dj.as_ref().unwrap().player_volume;
            m.handle(Msg::Player(Update::Event(Event::PlaybackChanged { status: Status::Playing })), cx);
            assert_eq!(m.dj.as_ref().unwrap().player_volume, played, "only the player's own volume changes how its sound is recorded");
            m.handle(Msg::Player(Update::Event(Event::VolumeChanged { volume: f64::from(played) })), cx);
            assert_eq!(m.playback.volume, 70);
            m.skip_to(1);
            assert_eq!(m.dj_queue().map(|s| s.uri.as_str()).collect::<Vec<_>>(), ["b"], "the songs before it stay");
            assert_eq!(m.dj.as_ref().unwrap().songs[1].as_ref().unwrap().uri, "c");
            m.dj_tick(cx);
            assert_eq!(sent(), [Command::Pause]);
            for _ in 0..crate::effects::dsp::RATE {
                effects::booth(|b| b.run([0.; 2]));
            }
            m.dj_tick(cx);
            assert_eq!(sent(), [Command::SkipNext, Command::SkipNext], "the old song must not start again");
            m.playback.item = Some(Entity { uri: "c".into(), ..Default::default() });
            m.dj_tick(cx);
            assert_eq!(sent(), [Command::Play { uri: None }]);
            assert_eq!(view().unwrap().live, 1);
            m.end_dj();
            assert_eq!(sent(), [Command::SetVolume { volume: 70 }]);
            assert!(m.dj.is_none() && view().is_none());

            m.playback.upcoming.clear();
            m.open_dj();
            m.go_to = None;
            for uri in ["x", "y", "z"] {
                m.held.push(song(uri));
            }
            m.load_song(song("found"), Some(1));
            assert_eq!(m.dj.as_ref().unwrap().songs[1], Some(song("found")), "its name shows at once");
            let settle = |m: &mut Model, cx: &mut Context<Model>| {
                m.dj_tick(cx);
                for _ in 0..crate::effects::dsp::RATE {
                    effects::booth(|b| b.run([0.; 2]));
                }
                m.dj_tick(cx);
                sent()
            };
            assert_eq!(settle(m, cx), [Command::Pause, Command::Play { uri: Some("found".into()) }]);
            m.playback.item = Some(Entity { uri: "found".into(), ..Default::default() });
            m.dj_tick(cx);
            sent();
            m.load_song(song("y"), Some(0));
            assert_eq!(settle(m, cx), [Command::Pause, Command::AddToQueue { uri: "y".into() }]);
            assert_eq!(m.held.items(), [song("x"), song("z")], "queued songs before it stay");

            m.playback.item = Some(Entity { uri: "y".into(), ..Default::default() });
            m.playback.position.position_ms = 61_000.;
            m.dj_tick(cx);
            sent();
            let sound = |m: &mut Model, cx: &mut Context<Model>, seconds: usize| {
                for i in 0..seconds * crate::effects::dsp::RATE {
                    if i % 480 == 0 {
                        effects::booth(Booth::block);
                    }
                    let loud = if m.playback.playing() { 0.1 } else { 0. };
                    effects::booth(|b| b.run([loud; 2]));
                    if i % 1440 == 0 {
                        m.dj_tick(cx);
                    }
                }
                sent()
            };
            effects::booth(|b| b.set_play(0, true));
            sound(m, cx, 5);
            m.playback.position.position_ms = 66_000.;
            m.playback.position.speed = 0.;
            m.load_song(song("w"), Some(1));
            settle(m, cx);
            m.playback.item = Some(Entity { uri: "w".into(), ..Default::default() });
            let came = sound(m, cx, 40);
            assert!(came.contains(&Command::Play { uri: Some("y".into()) }), "{came:?}");
            m.playback.item = Some(Entity { uri: "y".into(), ..Default::default() });
            let came = sound(m, cx, 2);
            let seeks: Vec<_> = came.iter().filter(|c| matches!(c, Command::Seek { .. })).collect();
            let [Command::Seek { position_ms }] = seeks[..] else { panic!("{came:?}") };
            assert!((64_000..64_100).contains(position_ms), "two seconds before it was left: {position_ms}");
            assert_eq!((view().unwrap().live, m.dj.as_ref().unwrap().songs[0].as_ref().unwrap().uri.as_str()), (0, "y"));

            m.history.push(Route::Liked);
            m.history.push(Route::Dj);
            m.toggle_dj();
            assert!(!m.dj.as_ref().unwrap().mixing());
            assert_eq!(m.go_to.take(), Some(Route::Liked), "the page before comes back at once");
            m.toggle_dj();
            assert_eq!(m.go_to, None);
            m.end_dj();
            effects::stop();
        });
    }
}
