use std::collections::HashMap;
use std::time::Instant;

use gpui::Context;
use serde::{Deserialize, Serialize};

use super::dj::view;
use super::Model;
use crate::backend::Request;
use crate::cache;
use crate::effects::{self, booth::{Booth, View}, script::{Knob, Shape, Step, Style}};
use crate::queue::Held;
use crate::sets::{self, Kept, Level, Set, Song};

const PREP: f32 = 9.;
const FAR_IN: f32 = 2.5;
const OUTRO: f32 = 8.;
const GUESS: f32 = 180.;
const UNKNOWN_TEMPO: f32 = 0.1;
const LOOK: std::time::Duration = std::time::Duration::from_secs(1);
const WAVE_AGE: std::time::Duration = std::time::Duration::from_secs(10 * 365 * 24 * 3600);

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Wave {
    pub beat: Option<f32>,
    pub loud: Vec<u8>,
    #[serde(skip)]
    fresh: bool,
}

impl Wave {
    fn loud_until(&self) -> Option<f32> {
        let known = self.loud.iter().filter(|v| **v > 0).count();
        let mean = self.loud.iter().map(|v| f32::from(*v)).sum::<f32>() / known.max(1) as f32;
        self.loud.iter().rposition(|v| f32::from(*v) > 0.75 * mean).map(|i| (i + 1) as f32 / 2.)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Start,
    On,
    Next { to: usize, deck: usize },
    Mixing { to: usize, deck: usize },
}

pub struct SetPlay {
    pub(super) id: u64,
    pub(super) at: Option<usize>,
    deck: usize,
    stage: Stage,
    pub(super) paused: bool,
    played: Vec<String>,
    now: bool,
}

#[derive(Default)]
pub struct SetDesk {
    pub(super) all: Vec<Kept>,
    pub(super) open: Option<u64>,
    pub(super) play: Option<SetPlay>,
    pub(super) taping: Option<HashMap<u32, Held>>,
    waves: HashMap<String, Wave>,
    looked: Option<Instant>,
}

impl SetDesk {
    pub(super) fn get(&self, id: u64) -> Option<&Kept> {
        self.all.iter().find(|k| k.id == id)
    }

    fn wave(&self, uri: &str) -> Option<&Wave> {
        self.waves.get(uri)
    }
}

fn shape_of(song: &Song, level: Level) -> Shape {
    match level {
        Level::Auto => Style::Blend.shape(16),
        Level::Basic | Level::Advanced => song.style.shape(song.beats),
        Level::Custom => song.shape(),
    }
}

pub(super) fn leaves(song: &Song, level: Level, wave: Option<&Wave>) -> f32 {
    if let Some(at) = song.recorded().or(song.leave).filter(|_| level >= Level::Advanced) {
        return at;
    }
    let long = if song.seconds > 0. { song.seconds } else { GUESS };
    let whole = wave.filter(|w| w.loud.len() as f32 / 2. > long * 0.9);
    let blend = shape_of(song, level).beats * wave.and_then(|w| w.beat).unwrap_or(0.5);
    let end = whole.and_then(Wave::loud_until).unwrap_or(long - OUTRO).min(long - OUTRO / 2.);
    (end - blend).max(long * 0.4)
}

fn after(set: &Set, at: Option<usize>, played: &[String], waves: &SetDesk) -> Option<usize> {
    let left = |i: &usize| !played.contains(&set.songs[*i].held.uri);
    if set.level != Level::Auto || at.is_none() {
        return (at.map_or(0, |i| i + 1)..set.songs.len()).find(left);
    }
    let beat = |i: usize| waves.wave(&set.songs[i].held.uri).and_then(|w| w.beat);
    let now = at.and_then(beat);
    let far = |i: usize| match (now, beat(i)) {
        (Some(a), Some(b)) => (a / b).log2().rem_euclid(1.).min((b / a).log2().rem_euclid(1.)),
        _ => UNKNOWN_TEMPO,
    };
    (0..set.songs.len()).filter(left).min_by(|a, b| far(*a).total_cmp(&far(*b)))
}

fn ready_deck(b: &mut Booth, deck: usize, song: &Song, level: Level) {
    if level < Level::Advanced {
        return;
    }
    let mut script = song.script.clone();
    if song.speed != 1. && !script.lines.iter().any(|(k, _)| *k == Knob::Speed) {
        script.lines.push((Knob::Speed, vec![(0., song.speed)]));
    }
    b.set_cues(deck, &song.cues);
    b.play_script(deck, script);
}

fn starts(song: &Song, level: Level) -> f32 {
    if level >= Level::Advanced { song.from } else { 0. }
}

impl Model {
    pub(super) fn read_sets(&mut self) {
        self.sets.all = crate::made::folder("sets").map(|d| sets::read_all(&d)).unwrap_or_default();
    }

    pub(super) fn add_set(&mut self, set: Set, keep: bool) {
        let mut kept = Kept::unsaved(set);
        if let Some(dir) = crate::made::folder("sets").filter(|_| keep) {
            kept.keep(&dir);
        }
        self.sets.all.retain(Kept::saved);
        self.sets.open = Some(kept.id);
        self.sets.all.push(kept);
        self.name_set_songs();
    }

    pub(super) fn new_set(&mut self) {
        let name = self.free_name("My set");
        self.add_set(Set { name, ..Default::default() }, true);
    }

    fn free_name(&self, plain: &str) -> String {
        (1..).map(|n| format!("{plain} {n}")).find(|n| !self.sets.all.iter().any(|k| k.set.name == *n)).unwrap_or_default()
    }

    fn name_set_songs(&mut self) {
        let mut asked = Vec::new();
        for song in self.sets.all.iter_mut().filter(|k| Some(k.id) == self.sets.open).flat_map(|k| &mut k.set.songs) {
            if song.held.name.is_empty() || song.seconds == 0. {
                asked.push(song.held.uri.clone());
            }
        }
        asked.dedup();
        if !asked.is_empty() {
            self.request(Request::NameSongs(asked));
        }
    }

    pub(super) fn set_song_named(&mut self, uri: &str, track: &crate::web_api::library::Track) {
        for kept in &mut self.sets.all {
            let mut changed = false;
            for song in kept.set.songs.iter_mut().filter(|s| s.held.uri == uri) {
                song.held = Held { uri: uri.to_owned(), ..Held::from(track) };
                song.seconds = track.duration_ms as f32 / 1000.;
                changed = true;
            }
            if changed && kept.saved() {
                kept.write();
            }
        }
    }

    pub(super) fn open_set(&mut self, id: Option<u64>) {
        self.sets.open = id;
        if id.is_none() {
            let playing = self.sets.play.as_ref().map(|p| p.id);
            self.sets.all.retain(|k| k.saved() || Some(k.id) == playing);
        }
        self.name_set_songs();
    }

    pub(super) fn edit_set(&mut self, id: u64, edit: impl FnOnce(&mut Set)) {
        self.tweak_set(id, edit);
        self.write_set(id);
    }

    pub(super) fn tweak_set(&mut self, id: u64, edit: impl FnOnce(&mut Set)) {
        if let Some(kept) = self.sets.all.iter_mut().find(|k| k.id == id) {
            edit(&mut kept.set);
        }
    }

    pub(super) fn write_set(&self, id: u64) {
        self.sets.get(id).into_iter().for_each(Kept::write);
    }

    pub(super) fn move_in_set(&mut self, id: u64, from: usize, to: usize) {
        let now = self.sets.play.as_mut().filter(|p| p.id == id).and_then(|p| p.at.as_mut());
        if let Some(at) = now {
            *at = match *at {
                a if a == from => to,
                a if from < a && a <= to => a - 1,
                a if to <= a && a < from => a + 1,
                a => a,
            };
        }
        self.edit_set(id, |s| {
            if from < s.songs.len() && to < s.songs.len() {
                let song = s.songs.remove(from);
                s.songs.insert(to, song);
            }
        });
    }

    pub(super) fn drop_from_set(&mut self, id: u64, i: usize) {
        if let Some(p) = self.sets.play.as_mut().filter(|p| p.id == id) {
            p.at = p.at.and_then(|at| if at >= i { at.checked_sub(1) } else { Some(at) });
        }
        self.edit_set(id, |s| {
            s.songs.remove(i);
        });
    }

    pub(super) fn keep_set(&mut self, id: u64) {
        if let (Some(dir), Some(kept)) = (crate::made::folder("sets"), self.sets.all.iter_mut().find(|k| k.id == id)) {
            kept.keep(&dir);
        }
    }

    pub(super) fn delete_set(&mut self, id: u64) {
        if self.sets.play.as_ref().is_some_and(|p| p.id == id) {
            self.stop_set();
        }
        if let Some(at) = self.sets.all.iter().position(|k| k.id == id) {
            self.sets.all.remove(at).delete();
        }
        self.sets.open = None;
    }

    pub(super) fn add_to_set(&mut self, songs: impl IntoIterator<Item = Held>) -> usize {
        let Some(id) = self.sets.open else { return 0 };
        let songs: Vec<Song> = songs.into_iter().filter_map(Song::new).collect();
        let mut added = 0;
        self.edit_set(id, |set| {
            let room = sets::SONGS_MOST - set.songs.len().min(sets::SONGS_MOST);
            added = room.min(songs.len());
            set.songs.extend(songs.into_iter().take(room));
        });
        self.name_set_songs();
        added
    }

    pub(super) fn wave_of(&mut self, uri: &str) -> Option<&Wave> {
        if !self.sets.waves.contains_key(uri) {
            let known = cache::load::<Wave>(&cache::heard_key(uri), WAVE_AGE).map(|c| c.data).unwrap_or_default();
            self.sets.waves.insert(uri.to_owned(), known);
        }
        self.sets.waves.get(uri).filter(|w| !w.loud.is_empty())
    }

    fn learn(&mut self) {
        if self.sets.looked.is_some_and(|t| t.elapsed() < LOOK) {
            return;
        }
        self.sets.looked = Some(Instant::now());
        let songs = self.dj.as_ref().map(|d| d.songs.clone()).unwrap_or_default();
        for (deck, song) in songs.iter().enumerate() {
            let Some(uri) = song.as_ref().map(|s| s.uri.clone()) else { continue };
            self.wave_of(&uri);
            let Some(wave) = self.sets.waves.get_mut(&uri) else { continue };
            effects::booth(|b| {
                if b.view().decks[deck].loading {
                    return;
                }
                let (beat, heard) = b.heard(deck);
                wave.fresh |= beat.is_some() && wave.beat.is_none();
                wave.beat = beat.or(wave.beat);
                if wave.loud.len() < heard.len() {
                    wave.loud.resize(heard.len(), 0);
                }
                for (known, now) in wave.loud.iter_mut().zip(heard).filter(|(_, now)| **now > 0) {
                    wave.fresh |= *known == 0;
                    *known = *now;
                }
            });
        }
        let on = |uri: &String| songs.iter().flatten().any(|s| s.uri == *uri);
        for (uri, wave) in self.sets.waves.iter_mut().filter(|(uri, w)| w.fresh && !on(uri)) {
            cache::save(&cache::heard_key(uri), wave);
            wave.fresh = false;
        }
    }

    pub(super) fn leave_sets(&mut self) {
        self.stop_taping();
        self.sets.play = None;
        for (uri, wave) in self.sets.waves.drain().filter(|(_, w)| w.fresh) {
            cache::save(&cache::heard_key(&uri), &wave);
        }
    }

    pub(super) fn play_set(&mut self, id: u64) {
        let Some(songs) = self.sets.get(id).map(|k| k.set.songs.clone()).filter(|s| !s.is_empty()) else { return };
        if self.dj.is_none() {
            self.open_dj();
        }
        let Some(v) = view() else { return };
        songs.iter().for_each(|s| {
            self.wave_of(&s.held.uri);
        });
        self.touch_decks();
        let main = usize::from(v.fade >= 0.5);
        let heard = v.decks[main].playing && v.decks[main].loaded;
        self.sets.play = Some(SetPlay { id, at: None, deck: main, stage: if heard { Stage::On } else { Stage::Start }, paused: false, played: Vec::new(), now: true });
        if !heard {
            self.first_song(0);
        }
    }

    fn first_song(&mut self, from: usize) {
        let Some(p) = &self.sets.play else { return };
        let (deck, id) = (p.deck, p.id);
        let Some((song, level)) = self.sets.get(id).and_then(|k| k.set.songs.get(from).map(|s| (s.clone(), k.set.level))) else {
            self.sets.play = None;
            return;
        };
        self.sets.play.iter_mut().for_each(|p| (p.at, p.stage) = (Some(from), Stage::Start));
        self.put_song(song.held.clone(), deck, starts(&song, level));
    }

    fn put_song(&mut self, song: Held, deck: usize, from: f32) {
        let load = self.how_to_load(&song);
        self.put_on(deck, Some(song), load);
        if let Some(d) = &mut self.dj {
            d.start = (from > FAR_IN).then_some(from);
        }
    }

    pub(super) fn stop_set(&mut self) {
        self.touch_decks();
        self.sets.play = None;
    }

    pub(super) fn touch_decks(&mut self) {
        if let Some(p) = self.sets.play.as_mut().filter(|p| !p.paused) {
            p.paused = true;
            effects::booth(Booth::take_over);
        }
    }

    pub(super) fn resume_set(&mut self) {
        let (Some(v), Some(mut p)) = (view(), self.sets.play.take()) else { return };
        let on = self.dj.as_ref().map(|d| d.songs.clone()).unwrap_or_default();
        let songs = self.sets.get(p.id).map(|k| (k.set.songs.clone(), k.set.level));
        if let Some((songs, level)) = songs {
            (p.deck, p.paused, p.stage) = (usize::from(v.fade >= 0.5), false, Stage::On);
            let same = |i: &usize| on[p.deck].as_ref().is_some_and(|h| h.uri == songs[*i].held.uri);
            let now = p.at.filter(|i| *i < songs.len()).into_iter().chain(0..songs.len()).find(same);
            p.now = now.is_none();
            p.at = now.or(p.at);
            effects::booth(|b| {
                if let Some(i) = now {
                    ready_deck(b, p.deck, &songs[i], level);
                }
                b.set_play(p.deck, true);
            });
            self.sets.play = Some(p);
        }
    }

    pub(super) fn next_in_set(&mut self) -> bool {
        match self.sets.play.as_mut().filter(|p| !p.paused) {
            Some(p) => {
                p.now = true;
                true
            }
            None => false,
        }
    }

    pub(super) fn set_tick(&mut self, cx: &mut Context<Self>) {
        let pads: Vec<_> = effects::booth(|b| b.take_pads().collect()).unwrap_or_default();
        if !pads.is_empty() {
            pads.into_iter().for_each(|(pad, on)| self.fx.pads[pad] = on);
            self.fx_changed();
        }
        let Some(v) = view() else { return };
        self.learn();
        if let (Some(tape), Some(dj)) = (&mut self.sets.taping, &self.dj) {
            for (deck, song) in v.decks.iter().zip(&dj.songs).filter(|(d, _)| d.loaded && !d.loading) {
                song.iter().for_each(|s| {
                    tape.insert(deck.number, s.clone());
                });
            }
        }
        let Some(mut p) = self.sets.play.take() else { return };
        let before = (p.at, p.stage);
        if self.go_on_with(&mut p, &v) {
            if before != (p.at, p.stage) {
                cx.notify();
            }
            if self.sets.play.is_none() {
                self.sets.play = Some(p);
            }
        } else {
            cx.notify();
        }
    }

    fn go_on_with(&mut self, p: &mut SetPlay, v: &View) -> bool {
        let Some((songs, level)) = self.sets.get(p.id).map(|k| (k.set.songs.len(), k.set.level)) else { return false };
        if p.paused {
            return true;
        }
        let song = |m: &Self, i: usize| m.sets.get(p.id).and_then(|k| k.set.songs.get(i)).cloned();
        let failed = self.dj.as_mut().is_some_and(|d| std::mem::take(&mut d.failed));
        let there = |deck: usize| v.decks[deck].loaded && !v.decks[deck].loading;
        let deck = &v.decks[p.deck];
        match p.stage {
            Stage::Start => {
                let Some(first) = p.at.and_then(|i| song(self, i)) else { return false };
                if failed {
                    p.played.push(first.held.uri);
                    let next = p.at.map_or(0, |i| i + 1);
                    if next >= songs {
                        return false;
                    }
                    self.sets.play = Some(SetPlay { played: std::mem::take(&mut p.played), ..*p });
                    self.first_song(next);
                } else if there(p.deck) {
                    effects::booth(|b| {
                        b.start_at(p.deck, starts(&first, level));
                        ready_deck(b, p.deck, &first, level);
                        b.set_fade(p.deck as f32);
                        b.set_play(1 - p.deck, false);
                        b.set_play(p.deck, true);
                    });
                    p.played.push(first.held.uri);
                    (p.stage, p.now) = (Stage::On, false);
                }
            }
            Stage::On => {
                let now = p.at.and_then(|i| song(self, i));
                let next = self.sets.get(p.id).and_then(|k| after(&k.set, p.at, &p.played, &self.sets));
                let time = deck.played;
                let Some((to, coming)) = next.and_then(|i| song(self, i).map(|s| (i, s))) else {
                    let over = now.is_none_or(|s| s.seconds > 0. && time >= s.seconds - 0.4);
                    if over || p.now {
                        effects::booth(|b| b.set_play(p.deck, false));
                    }
                    return !over && !p.now;
                };
                let early = now.map_or(0., |s| {
                    let leave = leaves(&s, level, self.sets.wave(&s.held.uri));
                    s.recorded().and_then(|_| s.script.first(&Step::Load)).filter(|_| level >= Level::Advanced).unwrap_or(leave - PREP)
                });
                if p.now || time >= early {
                    self.put_song(coming.held.clone(), 1 - p.deck, starts(&coming, level));
                    p.stage = Stage::Next { to, deck: 1 - p.deck };
                }
            }
            Stage::Next { to, deck: new } => {
                let Some(coming) = song(self, to) else {
                    p.stage = Stage::On;
                    return true;
                };
                if failed {
                    p.played.push(coming.held.uri);
                    p.stage = Stage::On;
                } else if there(new) && self.dj.as_ref().is_some_and(|d| d.sent.is_none()) {
                    let now = p.at.and_then(|i| song(self, i)).filter(|_| !p.now);
                    let recorded = now.as_ref().filter(|_| level >= Level::Advanced).and_then(Song::recorded);
                    let shape = now.as_ref().map_or_else(|| Style::Blend.shape(8), |s| shape_of(s, level));
                    let leave = now.map_or(deck.played, |s| leaves(&s, level, self.sets.wave(&s.held.uri)));
                    let beat = deck.beat_seconds as f32;
                    let beats = deck.beats as f32 + (leave - deck.played) / beat;
                    let on_beat = if deck.bpm.is_some() { leave + (beats.ceil() - beats) * beat } else { leave };
                    effects::booth(|b| {
                        ready_deck(b, new, &coming, level);
                        match recorded {
                            Some(at) => b.mix_into(new, at, coming.from, None),
                            None => b.mix_into(new, on_beat, starts(&coming, level), Some(shape)),
                        }
                    });
                    p.stage = Stage::Mixing { to, deck: new };
                }
            }
            Stage::Mixing { to, deck: new } => {
                if v.mixing.is_none() {
                    (p.at, p.deck, p.stage, p.now) = (Some(to), new, Stage::On, false);
                    p.played.extend(song(self, to).map(|s| s.held.uri));
                }
            }
        }
        if let (Some(i), Some(item)) = (p.at, &self.playback.item) {
            let (uri, long) = (item.uri.clone(), item.duration_ms() as f32 / 1000.);
            if song(self, i).is_some_and(|s| s.seconds == 0. && s.held.uri == uri) && long > 0. {
                self.edit_set(p.id, |set| set.songs[i].seconds = long);
            }
        }
        true
    }

    pub(super) fn toggle_taping(&mut self, cx: &mut Context<Self>) {
        if self.sets.taping.is_some() {
            if !self.stop_taping() {
                self.show_notice("Nothing was played, so there is no mix to keep".into(), cx);
            }
        } else if effects::booth(Booth::record).is_some() {
            self.sets.taping = Some(HashMap::new());
        }
    }

    fn stop_taping(&mut self) -> bool {
        let Some(names) = self.sets.taping.take() else { return false };
        let takes = effects::booth(|b| b.recorder.take()).flatten().map(|r| r.finish()).unwrap_or_default();
        let songs: Vec<Song> = takes
            .into_iter()
            .filter_map(|t| {
                let song = Song::new(names.get(&t.number)?.clone())?;
                Some(Song { from: t.begin, script: t.script, ..song })
            })
            .take(sets::SONGS_MOST)
            .collect();
        let any = !songs.is_empty();
        if any {
            let name = self.free_name("My mix");
            self.add_set(Set { name, level: Level::Advanced, songs }, true);
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::dsp::RATE;
    use crate::player::{Command, Entity, Health, Status};
    use crate::sets::tests::held;

    #[test]
    fn songs_leave_before_their_quiet_end_and_auto_picks_the_nearest_tempo() {
        let song = |i| Song { seconds: 200., ..Song::new(held(i)).unwrap() };
        let mut s = song(1);
        assert_eq!(leaves(&s, Level::Auto, None), 184.);
        let wave = Wave { beat: Some(0.5), loud: [vec![200; 340], vec![40; 60]].concat(), fresh: false };
        assert_eq!(leaves(&s, Level::Auto, Some(&wave)), 162., "the quiet end is not played alone");
        s.leave = Some(90.);
        assert_eq!([leaves(&s, Level::Basic, None), leaves(&s, Level::Advanced, None)], [184., 90.]);

        let mut desk = SetDesk::default();
        for (i, beat) in [(1, 0.5), (2, 0.4), (3, 0.98), (4, 0.7)] {
            desk.waves.insert(held(i).uri, Wave { beat: Some(beat), ..Default::default() });
        }
        let mut set = Set { songs: (1..=4).map(song).collect(), ..Default::default() };
        let played = |n: &[u128]| n.iter().map(|i| held(*i).uri).collect::<Vec<_>>();
        assert_eq!(after(&set, Some(0), &played(&[1]), &desk), Some(2), "half the tempo mixes as well as the same");
        assert_eq!(after(&set, Some(2), &played(&[1, 3]), &desk), Some(1));
        set.level = Level::Basic;
        assert_eq!(after(&set, Some(0), &played(&[1, 2]), &desk), Some(2), "a song that failed is passed over");
        assert_eq!(after(&set, Some(3), &[], &desk), None);
    }

    #[gpui::test]
    fn a_set_plays_through_skips_a_missing_song_and_gives_the_decks_back(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        if !effects::available() {
            return;
        }
        let _one = super::super::dj::tests::BOOTH.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = async_channel::unbounded();
        let model = cx.new(|_| Model::new(tx));
        model.update(cx, |m, cx| {
            m.prefs = Default::default();
            m.prefs.dj = true;
            m.playback.health = Health::Running;
            m.playback.is_active = true;
            let songs = (1..=4).map(|i| Song { seconds: 24., style: Style::Cut, ..Song::new(held(i)).unwrap() }).collect();
            m.sets.all = vec![Kept::unsaved(Set { name: "x".into(), level: Level::Basic, songs })];
            let id = m.sets.all[0].id;
            m.play_set(id);
            let missing = held(3).uri;
            let mut n = 0usize;
            let mut order: Vec<String> = Vec::new();
            let mut touched = false;
            for i in 0..RATE * 130 {
                if i % 480 == 0 {
                    effects::booth(|b| b.block_after(480.));
                }
                let beat = (n % (RATE / 2)) as f32 / RATE as f32;
                let x = if m.playback.playing() { (std::f32::consts::TAU * 60. * beat).sin() * (-beat * 18.).exp() * 0.7 + 0.001 } else { 0. };
                n += usize::from(m.playback.playing());
                effects::booth(|b| b.run([x; 2]));
                if i % 1440 != 0 {
                    continue;
                }
                m.dj_tick(cx);
                m.set_tick(cx);
                while let Ok(r) = rx.try_recv() {
                    match r {
                        Request::Player(Command::Play { uri: Some(uri) }) if uri != missing => {
                            m.playback.item = Some(Entity { uri, ..Default::default() });
                            (m.playback.status, n) = (Status::Playing, 0);
                        }
                        Request::Player(Command::Play { uri: Some(_) }) => m.dj.as_mut().unwrap().sent = Instant::now().checked_sub(std::time::Duration::from_secs(4)),
                        Request::Player(Command::Play { uri: None }) => m.playback.status = Status::Playing,
                        Request::Player(Command::Pause) => m.playback.status = Status::Paused,
                        _ => {}
                    }
                }
                let Some(p) = &m.sets.play else { break };
                if let Some(uri) = p.at.map(|a| held(a as u128 + 1).uri).filter(|u| order.last() != Some(u)) {
                    order.push(uri);
                }
                if order.len() == 2 && !touched && p.stage == Stage::On {
                    touched = true;
                    m.touch_decks();
                    assert!(m.sets.play.as_ref().unwrap().paused);
                    m.resume_set();
                    let p = m.sets.play.as_ref().unwrap();
                    assert_eq!((p.paused, p.at, p.now), (false, Some(1), false));
                }
            }
            assert_eq!(order, [1, 2, 4].map(|i| held(i).uri), "the missing song is passed over");
            assert!(m.sets.play.is_none() && touched, "it ends with the last song");
            assert!(view().unwrap().decks.iter().all(|d| !d.playing));
            m.end_dj();
            effects::stop();
        });
    }
}
