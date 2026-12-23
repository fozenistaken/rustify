use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use librespot_core::SpotifyId;
use serde::{Deserialize, Serialize};

use crate::effects::booth::CUES;
use crate::effects::dsp::Pad;
use crate::effects::script::{Knob, Points, SHAPE_BEATS, Script, Shape, Step, Style, TEXT_LONGEST, clean_name};
use crate::queue::Held;

pub const CODE: &str = "RUSTIFY-SET-1:";
pub const SONGS_MOST: usize = 60;
pub const BEATS: [u8; 5] = [4, 8, 16, 32, 64];
const FORMAT: u8 = 1;
const LOOP_TIMES: f32 = 2.;
const TRACK: &str = "spotify:track:";
const POINTS_MOST: u64 = 6000;
const STEPS_MOST: u64 = 4000;
const LONGEST_MS: u64 = 4 * 3600 * 1000;
const FINE: f32 = 500.;
const FILE_MOST: u64 = 2_000_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug, Default)]
pub enum Level {
    #[default]
    Auto,
    Basic,
    Advanced,
    Custom,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Auto, Level::Basic, Level::Advanced, Level::Custom];

    pub const fn name(self) -> &'static str {
        match self {
            Level::Auto => "Auto",
            Level::Basic => "Basic",
            Level::Advanced => "Advanced",
            Level::Custom => "Custom",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Song {
    pub held: Held,
    pub seconds: f32,
    pub from: f32,
    pub leave: Option<f32>,
    pub speed: f32,
    pub style: Style,
    pub beats: u8,
    pub text: Option<String>,
    pub cues: Vec<f32>,
    pub script: Script,
}

impl Song {
    pub fn new(held: Held) -> Option<Self> {
        id_of(&held.uri)?;
        Some(Self { held, seconds: 0., from: 0., leave: None, speed: 1., style: Style::Blend, beats: 16, text: None, cues: Vec::new(), script: Script::default() })
    }

    pub fn recorded(&self) -> Option<f32> {
        self.script.first(&Step::Next)
    }

    pub fn shape(&self) -> Shape {
        self.text.as_deref().and_then(|t| Shape::read(t).ok()).unwrap_or_else(|| self.style.shape(self.beats))
    }

    pub fn loops(&self) -> Vec<(f32, f32)> {
        let steps = &self.script.steps;
        let on = steps.iter().enumerate().filter(|(_, (_, s))| matches!(s, Step::Loop(b) if *b > 0));
        on.map(|(i, (at, _))| (*at, steps[i..].iter().find(|(_, s)| *s == Step::Loop(0)).map_or(self.seconds.max(*at), |(end, _)| *end))).collect()
    }

    fn shift(&mut self, after: f32, by: f32) {
        let move_on = |t: &mut f32| {
            if *t > after {
                *t = (*t + by).max(after);
            }
        };
        let points = self.script.lines.iter_mut().map(|(_, p)| p).chain([&mut self.script.fade]);
        points.flatten().map(|(t, _)| t).chain(self.script.steps.iter_mut().map(|(t, _)| t)).chain(self.leave.as_mut()).for_each(move_on);
    }

    pub fn add_loop(&mut self, at: f32, beats: u8, beat: f32) {
        let long = f32::from(beats) * beat;
        if at < long || self.loops().iter().any(|(from, to)| at + 0.1 > *from && at < *to) {
            return;
        }
        self.shift(at, LOOP_TIMES * long);
        let i = self.script.steps.partition_point(|(t, _)| *t <= at);
        self.script.steps.splice(i..i, [(at, Step::Loop(beats)), (at + LOOP_TIMES * long, Step::Loop(0))]);
    }

    pub fn remove_loop(&mut self, at: f32, close: f32) -> bool {
        let Some((from, to)) = self.loops().into_iter().find(|(from, to)| at > from - close && at < to + close) else { return false };
        self.script.steps.retain(|(t, s)| !(matches!(s, Step::Loop(_)) && *t >= from && *t <= to));
        self.shift(from, from - to);
        true
    }

    pub fn forget_recorded_mix(&mut self) {
        if let Some(at) = self.recorded() {
            self.leave = Some(at);
            self.script.steps.retain(|(_, s)| !matches!(s, Step::Next | Step::Load));
            self.script.fade.clear();
        }
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Set {
    pub name: String,
    pub level: Level,
    pub songs: Vec<Song>,
}

fn id_of(uri: &str) -> Option<SpotifyId> {
    SpotifyId::from_base62(uri.strip_prefix(TRACK)?).ok()
}

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn whole(&mut self, mut v: u64) {
        while v > 127 {
            self.0.push(v as u8 | 128);
            v >>= 7;
        }
        self.0.push(v as u8);
    }

    fn time(&mut self, seconds: f32) {
        self.whole((f64::from(seconds.max(0.)) * 1000.).round() as u64);
    }

    fn fine(&mut self, v: f32) {
        let v = (v * FINE).round() as i64;
        self.whole(((v << 1) ^ (v >> 63)) as u64);
    }

    fn text(&mut self, text: &str) {
        self.whole(text.len() as u64);
        self.0.extend(text.as_bytes());
    }

    fn points(&mut self, points: &Points) {
        self.whole(points.len() as u64);
        let mut before = 0;
        for (at, v) in points {
            let now = ms(*at).max(before);
            self.whole(now - before);
            self.fine(*v);
            before = now;
        }
    }

    fn script(&mut self, script: &Script) {
        self.whole(script.lines.len() as u64);
        for (knob, points) in &script.lines {
            self.0.push(*knob as u8);
            self.points(points);
        }
        self.points(&script.fade);
        self.whole(script.steps.len() as u64);
        let mut before = 0;
        for (at, step) in &script.steps {
            let now = ms(*at).max(before);
            self.whole(now - before);
            before = now;
            match step {
                Step::Loop(beats) => self.0.extend([0, *beats]),
                Step::Jump(to) => {
                    self.0.push(1);
                    self.time(*to);
                }
                Step::Match(on) => self.0.extend([2, u8::from(*on)]),
                Step::Lock(on) => self.0.extend([3, u8::from(*on)]),
                Step::Pad(pad, on) => self.0.extend([4, *pad, u8::from(*on)]),
                Step::Rest(long) => {
                    self.0.push(5);
                    self.time(*long);
                }
                Step::Brake(long) => {
                    self.0.push(6);
                    self.time(*long);
                }
                Step::Scratch(moves) => {
                    self.0.push(7);
                    self.points(moves);
                }
                Step::Load => self.0.push(8),
                Step::Next => self.0.push(9),
            }
        }
    }
}

fn ms(seconds: f32) -> u64 {
    (f64::from(seconds.max(0.)) * 1000.).round() as u64
}

struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (now, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(now)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn whole(&mut self, most: u64) -> Option<u64> {
        let mut v = 0;
        for shift in (0..63).step_by(7) {
            let b = self.byte()?;
            v |= u64::from(b & 127) << shift;
            if b < 128 {
                return (v <= most).then_some(v);
            }
        }
        None
    }

    fn time(&mut self) -> Option<f32> {
        self.whole(LONGEST_MS).map(|v| (v as f64 / 1000.) as f32)
    }

    fn fine(&mut self, (low, high): (f32, f32)) -> Option<f32> {
        let v = self.whole(1 << 32)?;
        let v = ((v >> 1) as i64 ^ -((v & 1) as i64)) as f32 / FINE;
        (low..=high).contains(&v).then_some(v)
    }

    fn flag(&mut self) -> Option<bool> {
        self.byte().filter(|b| *b < 2).map(|b| b == 1)
    }

    fn text(&mut self, most: usize) -> Option<String> {
        let n = self.whole(most as u64)?;
        String::from_utf8(self.take(n as usize)?.to_vec()).ok()
    }

    fn points(&mut self, range: (f32, f32)) -> Option<Points> {
        let mut at = 0;
        (0..self.whole(POINTS_MOST)?)
            .map(|_| {
                at += self.whole(LONGEST_MS)?;
                let v = self.fine(range)?;
                (at <= LONGEST_MS).then_some(((at as f64 / 1000.) as f32, v))
            })
            .collect()
    }

    fn script(&mut self) -> Option<Script> {
        let mut script = Script::default();
        for _ in 0..self.whole(Knob::ALL.len() as u64)? {
            let knob = *Knob::ALL.get(usize::from(self.byte()?))?;
            *script.line(knob) = self.points(knob.range())?;
        }
        script.fade = self.points((0., 1.))?;
        let mut at = 0;
        for _ in 0..self.whole(STEPS_MOST)? {
            at += self.whole(LONGEST_MS)?;
            let step = match self.byte()? {
                0 => Step::Loop(self.byte().filter(|b| [0, 1, 2, 4, 8, 16].contains(b))?),
                1 => Step::Jump(self.time()?),
                2 => Step::Match(self.flag()?),
                3 => Step::Lock(self.flag()?),
                4 => Step::Pad(self.byte().filter(|p| usize::from(*p) < Pad::ALL.len())?, self.flag()?),
                5 => Step::Rest(self.time()?),
                6 => Step::Brake(self.time()?),
                7 => Step::Scratch(self.points((-60., 60.))?),
                8 => Step::Load,
                9 => Step::Next,
                _ => return None,
            };
            if at > LONGEST_MS {
                return None;
            }
            script.steps.push(((at as f64 / 1000.) as f32, step));
        }
        Some(script)
    }
}

const FROM: u8 = 1;
const LEAVE: u8 = 2;
const SPEED: u8 = 4;
const TEXT: u8 = 8;
const SCRIPT: u8 = 16;
const MARKS: u8 = 32;

impl Set {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Out(vec![FORMAT, self.level as u8]);
        out.text(&self.name);
        out.whole(self.songs.len() as u64);
        for s in &self.songs {
            out.0.extend(id_of(&s.held.uri).map_or([0; 16], |id| id.to_raw()));
            out.0.extend([s.style as u8, s.beats]);
            let has = |on: bool, flag: u8| if on { flag } else { 0 };
            out.0.push(
                has(s.from > 0., FROM)
                    | has(s.leave.is_some(), LEAVE)
                    | has(s.speed != 1., SPEED)
                    | has(s.text.is_some(), TEXT)
                    | has(s.script != Script::default(), SCRIPT)
                    | has(!s.cues.is_empty(), MARKS),
            );
            if s.from > 0. {
                out.time(s.from);
            }
            s.leave.iter().for_each(|v| out.time(*v));
            if s.speed != 1. {
                out.fine(s.speed);
            }
            s.text.iter().for_each(|t| out.text(t));
            if s.script != Script::default() {
                out.script(&s.script);
            }
            if !s.cues.is_empty() {
                out.whole(s.cues.len() as u64);
                s.cues.iter().for_each(|c| out.time(*c));
            }
        }
        out.0
    }

    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        let mut r = In(data);
        if r.byte()? != FORMAT {
            return None;
        }
        let level = *Level::ALL.get(usize::from(r.byte()?))?;
        let name = clean_name(&r.text(200)?);
        let mut songs = Vec::new();
        for _ in 0..r.whole(SONGS_MOST as u64)? {
            let id = SpotifyId::from_raw(r.take(16)?).ok()?.to_base62().ok()?;
            let mut song = Song::new(Held { uri: format!("{TRACK}{id}"), name: String::new(), artists: String::new(), cover: None })?;
            song.style = *Style::ALL.get(usize::from(r.byte()?))?;
            song.beats = r.byte().filter(|b| SHAPE_BEATS.0 as u8 <= *b && *b <= SHAPE_BEATS.1 as u8)?;
            let has = r.byte().filter(|f| *f < 64)?;
            if has & FROM > 0 {
                song.from = r.time()?;
            }
            if has & LEAVE > 0 {
                song.leave = Some(r.time()?);
            }
            if has & SPEED > 0 {
                song.speed = r.fine(Knob::Speed.range())?;
            }
            if has & TEXT > 0 {
                song.text = Some(r.text(TEXT_LONGEST)?);
            }
            if has & SCRIPT > 0 {
                song.script = r.script()?;
            }
            if has & MARKS > 0 {
                song.cues = (0..r.whole(CUES as u64)?).map(|_| r.time()).collect::<Option<_>>()?;
            }
            songs.push(song);
        }
        r.0.is_empty().then_some(Self { name, level, songs })
    }

    pub fn code(&self) -> String {
        crate::share::pack(CODE, &self.bytes())
    }

    pub fn from_code(text: &str) -> Option<Self> {
        Self::from_bytes(&crate::share::unpack(CODE, text)?).filter(|s| !s.songs.is_empty())
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
struct Named {
    name: String,
    artists: String,
    cover: Option<String>,
    seconds: f32,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    code: String,
    #[serde(default)]
    songs: Vec<Named>,
}

pub struct Kept {
    pub id: u64,
    pub set: Set,
    file: Option<PathBuf>,
}

impl Kept {
    pub fn unsaved(set: Set) -> Self {
        Self::with(set, None)
    }

    fn with(set: Set, file: Option<PathBuf>) -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self { id: LAST.fetch_add(1, Ordering::Relaxed), set, file }
    }

    pub fn saved(&self) -> bool {
        self.file.is_some()
    }

    pub fn keep(&mut self, dir: &Path) {
        if self.file.is_none() && std::fs::create_dir_all(dir).is_ok() {
            self.file = Some(crate::made::free_file(dir, &self.set.name, "json"));
        }
        self.write();
    }

    pub fn write(&self) {
        let songs = self.set.songs.iter().map(|s| Named { name: s.held.name.clone(), artists: s.held.artists.clone(), cover: s.held.cover.clone(), seconds: s.seconds });
        let saved = Saved { code: self.set.code(), songs: songs.collect() };
        if let (Some(file), Ok(text)) = (&self.file, serde_json::to_vec_pretty(&saved)) {
            let fresh = file.with_extension("new");
            if std::fs::write(&fresh, text).is_ok() {
                let _ = std::fs::rename(fresh, file);
            }
        }
    }

    pub fn delete(&self) {
        self.file.iter().for_each(|f| {
            let _ = std::fs::remove_file(f);
        });
    }
}

pub fn read_all(dir: &Path) -> Vec<Kept> {
    let read = |file: PathBuf| {
        std::fs::metadata(&file).ok().filter(|m| m.len() <= FILE_MOST)?;
        let saved: Saved = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
        let mut set = Set::from_bytes(&crate::share::unpack(CODE, &saved.code)?)?;
        for (song, named) in set.songs.iter_mut().zip(saved.songs) {
            song.held = Held { uri: std::mem::take(&mut song.held.uri), name: named.name, artists: named.artists, cover: named.cover };
            song.seconds = named.seconds.clamp(0., LONGEST_MS as f32 / 1000.);
        }
        Some(Kept::with(set, Some(file)))
    };
    crate::made::files(dir, "json").into_iter().filter_map(read).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn held(i: u128) -> Held {
        let id = SpotifyId::from_raw(&(i.wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835) ^ (i << 77)).to_be_bytes()).unwrap();
        Held { uri: format!("{TRACK}{}", id.to_base62().unwrap()), name: format!("Song {i}"), artists: "Someone".into(), cover: None }
    }

    fn set(n: u128) -> Set {
        let songs = (1..=n).map(|i| Song { style: Style::ALL[i as usize % 5], beats: BEATS[i as usize % 5], ..Song::new(held(i)).unwrap() }).collect();
        Set { name: "Friday night, the long version".into(), level: Level::Basic, songs }
    }

    fn nameless(mut s: Set) -> Set {
        s.songs.iter_mut().for_each(|s| s.held = Held { uri: s.held.uri.clone(), name: String::new(), artists: String::new(), cover: None });
        s
    }

    fn busy() -> Set {
        let mut s = set(3);
        s.level = Level::Custom;
        let song = &mut s.songs[1];
        (song.from, song.leave, song.speed, song.cues) = (12.5, Some(151.25), 1.04, vec![30., 60.25]);
        song.text = Some("length 8\nout volume 0 1 8 0\n".into());
        song.script.lines = vec![(Knob::Bass, vec![(1., 0.), (2.5, -1.)]), (Knob::Speed, vec![(3., 0.96)])];
        song.script.fade = vec![(140., 0.), (151., 1.)];
        song.script.steps = vec![
            (1., Step::Loop(4)),
            (3., Step::Loop(0)),
            (4., Step::Jump(60.)),
            (5., Step::Match(true)),
            (5., Step::Lock(false)),
            (6., Step::Pad(1, true)),
            (7., Step::Rest(2.)),
            (8., Step::Brake(1.5)),
            (9., Step::Scratch(vec![(0., 0.), (0.5, -0.4)])),
            (130., Step::Load),
            (140., Step::Next),
        ];
        s
    }

    #[test]
    fn a_code_brings_back_the_whole_set_and_twenty_songs_fit_in_a_message() {
        let s = set(20);
        let code = s.code();
        println!("20 songs: {} characters", code.len());
        assert!(code.len() < 2000);
        assert_eq!(Set::from_code(&code), Some(nameless(s)));
        assert_eq!(Set::from_code(&busy().code()), Some(nameless(busy())));
        assert_eq!(Song::new(Held { uri: "spotify:episode:x".into(), ..held(1) }), None);
    }

    #[test]
    fn broken_and_hostile_codes_are_refused() {
        let whole = busy().bytes();
        for cut in 0..whole.len() {
            assert_eq!(Set::from_bytes(&whole[..cut]), None, "cut at {cut}");
        }
        for at in 0..whole.len() {
            for v in [0, 1, 7, 64, 127, 128, 255] {
                let mut bad = whole.clone();
                bad[at] = v;
                let Some(s) = Set::from_bytes(&bad) else { continue };
                assert!(s.songs.len() <= SONGS_MOST && s.name.chars().count() <= 40);
                for song in &s.songs {
                    assert!((0.5..=1.5).contains(&song.speed) && song.cues.len() <= CUES && (1..=64).contains(&song.beats));
                    for (knob, points) in &song.script.lines {
                        let (low, high) = knob.range();
                        assert!(points.iter().all(|(_, v)| (low..=high).contains(v)) && points.is_sorted_by_key(|(at, _)| *at));
                    }
                    song.shape();
                }
            }
        }
        assert_eq!(Set::from_code(&set(0).code()), None);
    }

    #[test]
    fn a_loop_moves_what_comes_after_it_and_gives_the_time_back() {
        let mut s = Song { leave: Some(100.), seconds: 200., ..Song::new(held(1)).unwrap() };
        *s.script.line(Knob::Bass) = vec![(10., 0.), (60., -1.)];
        let before = s.clone();
        s.add_loop(30., 4, 0.5);
        assert_eq!((s.loops(), s.leave, s.script.lines[0].1[1].0), (vec![(30., 34.)], Some(104.), 64.));
        s.add_loop(32., 4, 0.5);
        assert_eq!(s.loops().len(), 1, "no loop inside a loop");
        assert!(!s.remove_loop(80., 1.) && s.remove_loop(33., 1.));
        assert_eq!(s, before);
    }

    #[test]
    fn a_saved_set_keeps_its_names_and_a_recorded_mix_can_be_replaced() {
        let dir = std::env::temp_dir().join(format!("rustify-test-sets-{}", std::process::id()));
        let mut kept = Kept::unsaved(busy());
        assert!(!kept.saved());
        kept.write();
        assert!(read_all(&dir).is_empty(), "a preview leaves nothing behind");
        kept.set.songs[0].seconds = 200.;
        kept.keep(&dir);
        std::fs::write(dir.join("broken.json"), "{").unwrap();
        let all = read_all(&dir);
        assert_eq!((all.len(), &all[0].set), (1, &kept.set));
        all[0].delete();
        assert!(read_all(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        let song = &mut kept.set.songs[1];
        song.forget_recorded_mix();
        assert_eq!((song.recorded(), song.leave, song.script.fade.len(), song.script.steps.len()), (None, Some(140.), 0, 9));
    }
}
