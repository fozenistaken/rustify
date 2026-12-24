use super::dsp::{DEFAULT_BEAT, Filter, Frame, Glide, HOP, Pad, Params, RATE, Svf, TEMPO_HOPS, Tempo, Tone, mix};
use super::recorder::{Hands, Recorder};
use super::script::{Knob, Script, Shape, Step, What, value_at};

const SR: f64 = RATE as f64;
const BLOCK: usize = 1024;
const CHUNK: usize = 47 * BLOCK;
const CHUNKS: usize = 480;
const TAPE: usize = CHUNK * CHUNKS;
const BLOCKS: usize = TAPE / BLOCK;
const LOUDEST: f32 = 26_000.;
const FULL: f64 = 26. * SR;
const LOW: f64 = 22. * SR;
const PLENTY: f64 = 60. * SR;
const MOST: f64 = TAPE as f64 - PLENTY;
const SILENT: usize = RATE / 100;
const FADE_IN: usize = RATE * 35 / 100;
const FADE_OUT: usize = RATE * 3 / 10;
const MATCH: usize = RATE / 10;
const SEARCH: usize = RATE * 45 / 100;
const AGAIN: usize = 3 * RATE;
const PLAY_AGAIN: usize = RATE * 3 / 2;
const AHEAD: usize = RATE * 9 / 100;
const SPARE: f64 = 8. * SR;
const SEAM: f64 = SR / 200.;
const TEMPO_WINDOW: f64 = (TEMPO_HOPS * HOP) as f64;
const EDGE: f64 = 3.;

pub const REWIND_MS: f64 = 2000.;
const REWIND: usize = 2 * RATE;
const RESUMED: usize = RATE * 2195 / 1000;
pub const COLUMNS: usize = 256;
pub const BEFORE: usize = 96;
pub const BLOCK_SECONDS: f64 = BLOCK as f64 / SR;
const LOOPS: (u8, u8, u8) = (1, 4, 16);
pub const CUES: usize = 6;
pub const HOP_BEATS: f64 = 4.;
pub const SPEEDS: (f64, f64) = (0.5, 1.5);

const GRAIN: usize = RATE / 40;
const SEEK: usize = RATE / 80;
const PHRASE: f64 = 4.;
const HALF: usize = RATE / 2;
const HEARD_MOST: usize = 2400;
const HEARD_ENOUGH: usize = 12 * RATE;
const EASE: f64 = 0.0001;
const MATCHES: f64 = 0.08;

pub fn loudness(volume: u8) -> f32 {
    if volume == 0 { 0. } else { 10f32.powf((f32::from(volume) - 100.) / 40.) }
}

struct Tape {
    data: Vec<Box<[[i16; 2]]>>,
    loud: Vec<[u8; 2]>,
    head: usize,
    peak: [f32; 2],
    bass: Svf,
}

impl Tape {
    fn new() -> Self {
        Self { data: Vec::new(), loud: vec![[0; 2]; BLOCKS], head: 0, peak: [0.; 2], bass: Svf::new(150., 0.7) }
    }

    fn push(&mut self, x: Frame) {
        let chunk = self.head / CHUNK % CHUNKS;
        if chunk == self.data.len() {
            self.data.push(vec![[0; 2]; CHUNK].into());
        }
        self.data[chunk][self.head % CHUNK] = x.map(|v| (v * LOUDEST) as i16);
        let mono = (x[0] + x[1]) / 2.;
        let bass = self.bass.run(mono, 0).0;
        self.peak = [self.peak[0].max(mono.abs()), self.peak[1].max(bass.abs())];
        self.head += 1;
        if self.head.is_multiple_of(BLOCK) {
            self.loud[(self.head / BLOCK - 1) % BLOCKS] = self.peak.map(|v| (v.sqrt() * 255.) as u8);
            self.peak = [0.; 2];
        }
    }

    fn clear(&mut self) {
        self.data.clear();
        self.head = 0;
    }

    fn oldest(&self) -> usize {
        self.head.saturating_sub(TAPE - BLOCK)
    }

    fn at(&self, i: isize) -> Frame {
        if i < self.oldest() as isize || i >= self.head as isize {
            return [0.; 2];
        }
        let i = i as usize;
        self.data[i / CHUNK % CHUNKS][i % CHUNK].map(|v| f32::from(v) / LOUDEST)
    }

    fn read(&self, pos: f64) -> Frame {
        let (i, t) = (pos.floor() as isize, pos.fract() as f32);
        if t == 0. {
            return self.at(i);
        }
        let (a, b, c, d) = (self.at(i - 1), self.at(i), self.at(i + 1), self.at(i + 2));
        std::array::from_fn(|k| {
            let c1 = (c[k] - a[k]) / 2.;
            let c2 = a[k] - 2.5 * b[k] + 2. * c[k] - d[k] / 2.;
            let c3 = (d[k] - a[k]) / 2. + 1.5 * (b[k] - c[k]);
            ((c3 * t + c2) * t + c1) * t + b[k]
        })
    }

    fn block(&self, i: isize) -> [u8; 2] {
        let known = (self.oldest() / BLOCK) as isize..(self.head / BLOCK) as isize;
        if known.contains(&i) { self.loud[i as usize % BLOCKS] } else { [0; 2] }
    }
}

struct Stretch {
    grains: [f64; 2],
    at: usize,
    wet: Glide,
}

impl Stretch {
    fn run(&mut self, tape: &Tape, pos: f64, rate: f64, on: bool) -> Option<(Frame, f32)> {
        let wet = self.wet.to(if on { 1. } else { 0. });
        if wet == 0. {
            self.at = 0;
            self.grains = [pos - GRAIN as f64; 2];
            return None;
        }
        if self.at == 0 {
            let old = self.grains[1];
            self.grains = [old, self.near(tape, old + GRAIN as f64, pos + GRAIN as f64 * (rate - 1.))];
        }
        let t = self.at as f64;
        let w = (1. - (std::f64::consts::PI * t / GRAIN as f64).cos()) as f32 / 2.;
        let (a, b) = (tape.read(self.grains[0] + GRAIN as f64 + t), tape.read(self.grains[1] + t));
        self.at = (self.at + 1) % GRAIN;
        Some((std::array::from_fn(|c| mix(a[c], b[c], w)), wet))
    }

    fn near(&self, tape: &Tape, follows: f64, goal: f64) -> f64 {
        let (follows, goal) = (follows as isize, goal as isize);
        let off = |shift: isize, step: usize| -> f32 {
            (0..GRAIN as isize).step_by(step).map(|k| (tape.at(follows + k)[0] - tape.at(goal + shift + k)[0]).powi(2)).sum()
        };
        let best = |range: std::ops::RangeInclusive<isize>, by: usize, step: usize| range.step_by(by).map(|s| (s, off(s, step))).min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(s, _)| s);
        let rough = best(-(SEEK as isize)..=SEEK as isize, 6, 8);
        (goal + best(rough - 5..=rough + 5, 1, 4)) as f64
    }
}

#[derive(Clone, Copy)]
struct Ring {
    end: f64,
    len: f64,
    beats: u8,
    held: bool,
}

struct Grid {
    heard: usize,
    beat: f64,
    anchor: f64,
}

struct Deck {
    tape: Tape,
    tempo: Tempo,
    grids: Vec<Grid>,
    whole: bool,
    pos: f64,
    rate: f64,
    speed: f64,
    pull: f64,
    play: bool,
    sync: bool,
    loading: bool,
    ring: Option<Ring>,
    loop_size: u8,
    cues: [Option<f64>; CUES],
    left: Option<(f64, f64)>,
    grab: Option<(f64, f64)>,
    end: Option<usize>,
    player_at: usize,
    unused: bool,
    turn: f32,
    filter: Filter,
    no_bass: bool,
    tones: [f32; 3],
    tone: Tone,
    volume: f32,
    lock: bool,
    stretch: Stretch,
    ahead: bool,
    level: f32,
    played: f64,
    tape_from: f64,
    heard: Vec<u8>,
    loudest: f32,
    jumped: Option<(f64, f64)>,
    ease: bool,
    script: Option<(Script, usize)>,
    rest: f64,
    drag: Option<f64>,
    number: u32,
}

impl Deck {
    fn new() -> Self {
        Self {
            tape: Tape::new(),
            tempo: Tempo::new(),
            grids: Vec::new(),
            whole: false,
            pos: 0.,
            rate: 0.,
            speed: 1.,
            pull: 0.,
            play: false,
            sync: false,
            loading: false,
            ring: None,
            loop_size: LOOPS.1,
            cues: [None; CUES],
            left: None,
            grab: None,
            end: None,
            player_at: 0,
            unused: false,
            turn: 0.,
            filter: Filter::new(),
            no_bass: false,
            tones: [0.; 3],
            tone: Tone::new(),
            volume: 1.,
            lock: false,
            stretch: Stretch { grains: [0.; 2], at: 0, wet: Glide::new(0., 8.) },
            ahead: false,
            level: 0.,
            played: 0.,
            tape_from: 0.,
            heard: Vec::new(),
            loudest: 0.,
            jumped: None,
            ease: false,
            script: None,
            rest: 0.,
            drag: None,
            number: 0,
        }
    }

    fn clear(&mut self, play: bool) {
        self.tape.clear();
        self.tempo = Tempo::new();
        self.grids.clear();
        self.whole = false;
        (self.pos, self.rate, self.speed, self.pull) = (0., 0., 1., 0.);
        (self.play, self.loading) = (play, true);
        (self.ring, self.grab, self.end) = (None, None, None);
        (self.cues, self.left) = ([None; CUES], None);
        self.unused = !play;
        (self.played, self.jumped, self.ease, self.rest, self.drag) = (0., None, false, 0., None);
        self.script = None;
        (self.tape_from, self.loudest) = (0., 0.);
        self.heard.clear();
        self.volume = 1.;
    }

    fn knob(&self, knob: Knob) -> f32 {
        match knob {
            Knob::Volume => self.volume,
            Knob::High => self.tones[0],
            Knob::Mid => self.tones[1],
            Knob::Bass => if self.no_bass { -1. } else { self.tones[2] },
            Knob::Filter => self.turn,
            Knob::Speed => self.speed as f32,
        }
    }

    fn turn_knob(&mut self, knob: Knob, v: f32) {
        match knob {
            Knob::Volume => self.volume = v,
            Knob::High => self.tones[0] = v,
            Knob::Mid => self.tones[1] = v,
            Knob::Bass => (self.tones[2], self.no_bass) = (v, false),
            Knob::Filter => self.turn = v,
            Knob::Speed => (self.speed, self.ease) = (f64::from(v).clamp(SPEEDS.0, SPEEDS.1), false),
        }
    }

    fn time(&self) -> f32 {
        (self.played / SR) as f32
    }

    fn hop(&mut self, to: f64) {
        self.left = Some((self.pos, SEAM));
        self.pos = to;
        self.jumped = Some((to + self.tape_from, self.played));
    }

    fn can_hop(&self, beats: f64) -> bool {
        let to = self.pos + beats * self.beat();
        self.tape.head > 0 && to >= self.tape.oldest() as f64 && to <= self.limit() - EDGE
    }

    fn ready(&self) -> bool {
        !self.loading && (self.tempo.found || self.tape.head > HEARD_ENOUGH)
    }

    fn push(&mut self, x: Frame) {
        self.tape.push(x);
        self.tempo.hear(x);
        if self.tempo.found && self.tape.head.is_multiple_of(RATE) {
            self.grids.push(Grid { heard: self.tape.head, beat: f64::from(self.tempo.beat) * SR, anchor: self.tempo.anchor });
        }
        self.loudest = self.loudest.max(x[0].abs());
        if self.tape.head.is_multiple_of(HALF) {
            let at = (self.tape.head + self.tape_from as usize) / HALF - 1;
            if at < HEARD_MOST {
                self.heard.resize(self.heard.len().max(at + 1), 0);
                self.heard[at] = (self.loudest.min(1.).sqrt() * 255.) as u8;
            }
            self.loudest = 0.;
        }
    }

    fn grid(&self) -> (f64, f64) {
        let next = self.grids.partition_point(|g| (g.heard as f64) < self.pos + TEMPO_WINDOW / 2.);
        self.grids.get(next).map_or((f64::from(self.tempo.beat) * SR, self.tempo.anchor), |g| (g.beat, g.anchor))
    }

    fn beat(&self) -> f64 {
        self.grid().0
    }

    fn beats(&self) -> f64 {
        let (beat, anchor) = self.grid();
        (self.pos - anchor) / beat
    }

    fn back_to(&mut self, head: usize) {
        self.tape.head = head;
        self.tempo.rewind(head);
        self.grids.retain(|g| g.heard <= head);
    }

    fn limit(&self) -> f64 {
        self.end.unwrap_or(self.tape.head) as f64
    }

    fn clean_end(&self) -> usize {
        self.end.unwrap_or(self.tape.head.saturating_sub(SILENT + FADE_OUT))
    }

    fn lead(&self) -> f64 {
        self.limit() - self.pos
    }

    fn set_loop(&mut self, beats: u8) {
        if beats == 0 {
            self.ring = None;
            return;
        }
        let end = self.ring.map_or(self.pos, |r| r.end);
        let room = end - self.tape.oldest() as f64 - SEAM;
        let mut beats = beats;
        while beats > 1 && f64::from(beats) * self.beat() > room {
            beats /= 2;
        }
        let len = f64::from(beats) * self.beat();
        if len > room {
            return;
        }
        while self.pos < end - len {
            self.pos += len;
        }
        self.ring = Some(Ring { end, len, beats, held: false });
    }

    fn cue(&self, cue: usize) -> Option<f64> {
        self.cues[cue].filter(|at| *at >= self.tape.oldest() as f64 && *at <= self.limit() - EDGE)
    }

    fn hold_last_beats(&mut self) {
        self.pos = self.pos.min(self.limit());
        self.ring = None;
        self.set_loop(LOOPS.2);
        self.ring.iter_mut().for_each(|r| r.held = true);
        self.play &= self.ring.is_some();
    }

    fn next(&mut self, brake: bool) -> Frame {
        let (want, seconds) = match self.grab {
            Some((_, goal)) => (((goal - self.pos) / (0.02 * SR)).clamp(-12., 12.), 0.004),
            None if self.play && !brake => (self.speed * (1. + self.pull), 0.05),
            None => (0., if brake { 0.45 } else { 0.05 }),
        };
        self.rate += (want - self.rate) / (seconds * SR);
        if (want - self.rate).abs() < 1e-4 {
            self.rate = want;
        }
        let live = self.end.is_none();
        if live && self.rate > 1. && self.grab.is_none() {
            self.rate = self.rate.min(1. + (self.lead() - EDGE).max(0.) / SR / 2.);
        }
        let mut y = self.tape.read(self.pos);
        if let Some(r) = self.ring
            && self.pos > r.end - SEAM
            && self.pos < r.end
        {
            let before = self.tape.read(self.pos - r.len);
            let t = ((self.pos - r.end + SEAM) / SEAM) as f32;
            y = std::array::from_fn(|c| mix(y[c], before[c], t));
        }
        if let Some((from, left)) = self.left {
            let before = self.tape.read(from);
            let t = (left / SEAM) as f32;
            y = std::array::from_fn(|c| mix(y[c], before[c], t));
            self.left = (left > 1.).then_some((from + self.rate, left - 1.));
        }
        let locked = self.lock && self.grab.is_none() && !brake && self.rate > 0.4 && (self.rate - 1.).abs() > 1e-3;
        let room = SEEK as f64 + 2. * GRAIN as f64 * (1. - self.rate).max(0.) + 64.;
        let steady = self.stretch.run(&self.tape, self.pos, self.rate, locked && self.lead() > room);
        if let Some((held, wet)) = steady {
            y = std::array::from_fn(|c| mix(y[c], held[c], wet));
        }
        self.pos += self.rate;
        self.played += self.rate;
        if self.grab.is_none() {
            match self.ring {
                Some(r) if self.pos >= r.end => self.pos -= r.len,
                None if !live && self.pos >= self.limit() - EDGE => self.hold_last_beats(),
                _ => {}
            }
        }
        self.pos = self.pos.min(self.limit() - EDGE).max(self.tape.oldest() as f64);
        let heard = (self.rate.abs() as f32 * 6.).min(1.);
        let y = self.filter.run(y.map(|v| v * heard), self.turn);
        let y = self.tone.run(y, [Knob::High, Knob::Mid, Knob::Bass].map(|k| self.knob(k)));
        let peak = y[0].abs().max(y[1].abs());
        self.level = if peak > self.level { peak } else { self.level * 0.99985 };
        y
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Want {
    Pause,
    Resume,
    Play,
    Load,
    Return,
    Close { deck: usize, lead_ms: f64, play: bool },
}

#[derive(Clone, Copy)]
enum Then {
    Rest,
    Load(usize, bool),
    Return,
    Join,
    Close,
}

enum Feed {
    Run,
    Stopping { quiet: usize, waited: usize, then: Then },
    Stopped,
    Closed,
    Waiting(usize),
    Joining { got: Vec<Frame>, waited: usize },
    Fetching,
    Repeating(usize),
}

#[derive(Clone, Copy)]
pub struct DeckView {
    pub loading: bool,
    pub loaded: bool,
    pub whole: bool,
    pub playing: bool,
    pub sync: bool,
    pub speed: f32,
    pub rate: f32,
    pub bpm: Option<f32>,
    pub beats: f64,
    pub beat_seconds: f64,
    pub seconds: f64,
    pub lead: f32,
    pub loop_beats: u8,
    pub loop_size: u8,
    pub cues: [Option<f32>; CUES],
    pub no_bass: bool,
    pub tones: [f32; 3],
    pub filter: f32,
    pub volume: f32,
    pub lock: bool,
    pub ahead: bool,
    pub can_hop: [bool; 2],
    pub played: f32,
    pub number: u32,
    pub level: f32,
    pub wave: [[u8; 2]; COLUMNS],
    pub wave_from: f32,
}

#[derive(Clone, Copy)]
pub struct View {
    pub decks: [DeckView; 2],
    pub live: usize,
    pub fade: f32,
    pub sliding: bool,
    pub mixing: Option<Mixing>,
    pub brake: bool,
    pub at: std::time::Instant,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mixing {
    pub to: usize,
    pub started: bool,
}

struct Mix {
    to: usize,
    at: f32,
    shape: Option<Shape>,
    begin: f32,
    beats: f64,
    since: Option<f64>,
}

impl View {
    pub fn front(&self) -> usize {
        let side = usize::from(self.fade >= 0.5);
        match self.decks.each_ref().map(|d| d.playing && d.loaded) {
            [true, false] => 0,
            [false, true] => 1,
            _ if self.decks[side].loaded => side,
            _ => self.live,
        }
    }

    pub fn free(&self) -> usize {
        usize::from(self.fade < 0.5)
    }
}

pub struct Booth {
    decks: [Deck; 2],
    live: usize,
    feed: Feed,
    want: Option<Want>,
    fade: f32,
    slide: Option<(f32, f32)>,
    asked: bool,
    match_new: bool,
    gains: [Glide; 2],
    out: Glide,
    brake: bool,
    mix: Option<Mix>,
    volumes: Option<[f32; 2]>,
    levels: [f32; Pad::ALL.len()],
    pads: [bool; Pad::ALL.len()],
    set_pads: [Option<bool>; Pad::ALL.len()],
    slow: f64,
    phones: Frame,
    pub recorder: Option<Recorder>,
    taped: f32,
    volume: f32,
    at: std::time::Instant,
}

fn wrap(beats: f64) -> f64 {
    beats - beats.round()
}

impl Booth {
    pub fn new(playing: bool, volume: u8) -> Self {
        let mut decks = [Deck::new(), Deck::new()];
        decks[0].play = playing;
        decks[0].rate = if playing { 1. } else { 0. };
        decks[0].loading = !playing;
        Self {
            decks,
            live: 0,
            feed: if playing { Feed::Run } else { Feed::Waiting(0) },
            want: (!playing).then_some(Want::Play),
            fade: 0.,
            slide: None,
            asked: false,
            match_new: false,
            gains: [Glide::new(1., 8.), Glide::new(0., 8.)],
            out: Glide::new(1., 20.),
            brake: false,
            mix: None,
            volumes: None,
            levels: [0.; Pad::ALL.len()],
            pads: [false; Pad::ALL.len()],
            set_pads: [None; Pad::ALL.len()],
            slow: 0.,
            phones: [0.; 2],
            recorder: None,
            taped: loudness(volume),
            volume: loudness(volume),
            at: std::time::Instant::now(),
        }
    }

    pub fn prefer(&mut self, loop_beats: u8, match_new: bool) {
        self.decks.iter_mut().for_each(|d| d.loop_size = loop_beats);
        self.match_new = match_new;
    }

    pub fn take_want(&mut self) -> Option<Want> {
        self.want.take()
    }

    pub fn set_volume(&mut self, volume: u8) {
        self.volume = loudness(volume);
    }

    pub fn player_volume(&mut self, volume: u8) {
        self.taped = loudness(volume);
    }

    pub fn set_play(&mut self, deck: usize, play: bool) {
        if play && !self.decks[deck].play && self.decks[deck].sync {
            let off = self.apart(deck);
            let d = &mut self.decks[deck];
            let beat = d.beat();
            let to = d.pos + off * beat;
            d.pos = if to < d.tape.oldest() as f64 { to + beat } else if to > d.limit() - EDGE { to - beat } else { to };
        }
        self.decks[deck].play = play;
        self.decks[deck].unused &= !play;
    }

    pub fn set_speed(&mut self, deck: usize, speed: f64) {
        let d = &mut self.decks[deck];
        (d.speed, d.sync, d.pull, d.ease) = (speed.clamp(SPEEDS.0, SPEEDS.1), false, 0., false);
    }

    pub fn set_filter(&mut self, deck: usize, turn: f32) {
        self.turn_knob(deck, Knob::Filter, turn);
    }

    pub fn turn_knob(&mut self, deck: usize, knob: Knob, v: f32) {
        let (low, high) = knob.range();
        self.decks[deck].turn_knob(knob, v.clamp(low, high));
    }

    pub fn toggle_lock(&mut self, deck: usize) {
        self.decks[deck].lock ^= true;
    }

    pub fn toggle_ahead(&mut self, deck: usize) {
        self.decks[deck].ahead ^= true;
    }

    pub fn jump(&mut self, deck: usize, beats: f64) {
        let d = &mut self.decks[deck];
        if d.can_hop(beats) {
            let by = beats * d.beat();
            d.ring = d.ring.map(|r| Ring { end: r.end + by, ..r }).filter(|r| r.end <= d.limit() && r.end - r.len >= d.tape.oldest() as f64);
            d.hop(d.pos + by);
        }
    }

    pub fn set_brake(&mut self, on: bool) {
        self.brake = on;
    }

    pub fn toggle_sync(&mut self, deck: usize) {
        let on = !self.decks[deck].sync;
        self.decks[1 - deck].sync = false;
        self.decks[1 - deck].pull = 0.;
        (self.decks[deck].sync, self.decks[deck].pull) = (on, 0.);
        self.follow();
    }

    pub fn toggle_loop(&mut self, deck: usize) {
        let d = &mut self.decks[deck];
        d.set_loop(if d.ring.is_some() { 0 } else { d.loop_size });
        if deck != self.live {
            self.asked = d.ring.is_none();
        }
    }

    pub fn resize_loop(&mut self, deck: usize, longer: bool) {
        let d = &mut self.decks[deck];
        let now = d.ring.map_or(d.loop_size, |r| r.beats);
        d.loop_size = if longer { now * 2 } else { now / 2 }.clamp(LOOPS.0, LOOPS.2);
        if d.ring.is_some() {
            d.set_loop(d.loop_size);
        }
    }

    pub fn press_cue(&mut self, deck: usize, cue: usize) {
        let d = &mut self.decks[deck];
        if d.tape.head == 0 {
            return;
        }
        let Some(to) = d.cue(cue) else {
            d.cues[cue] = Some(d.pos);
            return;
        };
        d.hop(to);
        d.ring = None;
        if !d.play {
            self.set_play(deck, true);
        }
    }

    pub fn clear_cue(&mut self, deck: usize, cue: usize) {
        self.decks[deck].cues[cue] = None;
    }

    pub fn toggle_bass(&mut self, deck: usize) {
        let d = &mut self.decks[deck];
        d.no_bass = !d.no_bass && d.tones[2] > -1.;
        if !d.no_bass {
            d.tones[2] = d.tones[2].max(0.);
        }
    }

    pub fn scratch(&mut self, deck: usize, seconds: Option<f64>) {
        let d = &mut self.decks[deck];
        d.grab = seconds.map(|s| {
            let from = d.grab.map_or(d.pos, |(from, _)| from);
            (from, (from + s * SR).clamp(d.tape.oldest() as f64, (d.limit() - EDGE).max(0.)))
        });
    }

    pub fn set_fade(&mut self, fade: f32) {
        (self.fade, self.slide) = (fade.clamp(0., 1.), None);
    }

    pub fn slide(&mut self, beats: u8) {
        let to = match self.slide {
            Some((to, _)) => 1. - to,
            None if self.fade < 0.5 => 1.,
            None => 0.,
        };
        let from = &self.decks[usize::from(self.fade >= 0.5)];
        let frames = f64::from(beats) * from.beat() / from.speed;
        self.slide = Some((to, (1. / frames) as f32));
    }

    pub fn cue(&mut self, deck: usize, play: bool) {
        if self.live != deck && !matches!(self.feed, Feed::Stopping { then: Then::Load(..), .. }) {
            self.leave();
        }
        self.asked = false;
        self.decks[deck].loading = true;
        self.stop_for(Then::Load(deck, play));
    }

    fn leave(&mut self) {
        let old = &mut self.decks[self.live];
        let end = old.clean_end();
        (old.end, old.player_at) = match &self.feed {
            Feed::Run => (Some(old.tape.head), old.tape.head + AHEAD),
            Feed::Stopping { then: Then::Rest, .. } => (Some(end), old.tape.head),
            Feed::Joining { got, .. } => (Some(end), (old.player_at + got.len() + AHEAD).saturating_sub(REWIND)),
            Feed::Repeating(left) => (Some(end), (end + AHEAD).saturating_sub(*left)),
            _ => (Some(end), old.player_at),
        };
        if old.lead() < SR / 2. && old.ring.is_none() {
            old.hold_last_beats();
        }
    }

    fn needs_the_player(&self) -> bool {
        let (live, other) = (&self.decks[self.live], &self.decks[1 - self.live]);
        let resting = matches!(self.feed, Feed::Stopped);
        if other.end.is_none() || !(resting || matches!(self.feed, Feed::Run)) {
            return false;
        }
        let done = live.whole && resting;
        if !other.whole && (done && (other.unused || other.play) || other.unused && live.lead() > PLENTY) {
            return true;
        }
        if !other.play || other.lead() >= LOW {
            return false;
        }
        let enough = done || !other.whole && live.lead() > FULL;
        let side = if self.live == 0 { 1. - self.fade } else { self.fade };
        let idle = !live.play || side <= 0.;
        idle && (enough || !live.unused) || self.asked && live.lead() >= SPARE
    }

    pub fn song_ends(&mut self) {
        let deck = &mut self.decks[self.live];
        if matches!(self.feed, Feed::Run) && self.want.is_none() && (!deck.play || deck.lead() > LOW) {
            deck.whole = true;
            self.stop_for(Then::Rest);
        }
    }

    pub fn move_by(&mut self, deck: usize, seconds: f64) -> bool {
        let d = &mut self.decks[deck];
        let to = d.pos + seconds * SR;
        let there = d.tape.head > 0 && to >= d.tape.oldest() as f64 && to <= d.limit() - EDGE;
        if there {
            d.ring = None;
            d.hop(to);
        }
        there
    }

    fn hand_over(&mut self) {
        self.leave();
        self.asked = false;
        if matches!(self.feed, Feed::Stopped) { self.stopped(Then::Return) } else { self.stop_for(Then::Return) }
    }

    pub fn fetched(&mut self) {
        if matches!(self.feed, Feed::Fetching) {
            self.stop_for(Then::Join);
        }
    }

    fn listen(&mut self) {
        self.want = Some(Want::Resume);
        self.feed = Feed::Joining { got: Vec::with_capacity(FADE_IN + MATCH), waited: 0 };
    }

    pub fn close(&mut self) {
        self.stop_for(Then::Close);
    }

    fn stop_for(&mut self, then: Then) {
        self.want = Some(Want::Pause);
        self.feed = Feed::Stopping { quiet: 0, waited: 0, then };
    }

    fn stopped(&mut self, then: Then) {
        self.feed = Feed::Stopped;
        match then {
            Then::Rest => {
                let deck = &mut self.decks[self.live];
                deck.player_at = (deck.tape.head + REWIND).saturating_sub(SILENT + RESUMED);
            }
            Then::Return => {
                self.live = 1 - self.live;
                self.feed = Feed::Fetching;
                self.want = Some(Want::Return);
            }
            Then::Join => self.listen(),
            Then::Load(deck, play) => {
                let number = self.decks.iter().map(|d| d.number).max().unwrap_or(0) + 1;
                self.decks[deck].clear(play);
                self.decks[deck].number = number;
                self.decks[deck].sync |= self.match_new;
                (self.decks[1 - deck].sync, self.decks[1 - deck].pull) = (false, 0.);
                self.live = deck;
                self.feed = Feed::Waiting(0);
                self.want = Some(Want::Load);
            }
            Then::Close => {
                self.feed = Feed::Closed;
                let deck = self.main();
                let lead = self.decks[deck].lead();
                self.want = Some(Want::Close { deck, lead_ms: (lead - EDGE).max(0.) / SR * 1000., play: self.decks[deck].play });
            }
        }
    }

    fn feed(&mut self, x: Frame) {
        let silent = x == [0.; 2];
        let deck = &mut self.decks[self.live];
        match &mut self.feed {
            Feed::Run => deck.push(x),
            Feed::Stopped | Feed::Closed | Feed::Fetching => {}
            Feed::Stopping { quiet, waited, then } => {
                if matches!(then, Then::Rest | Then::Close) {
                    deck.push(x);
                }
                *quiet = if silent && self.want.is_none() { *quiet + 1 } else { 0 };
                *waited += 1;
                if *quiet >= SILENT {
                    let then = *then;
                    self.stopped(then);
                } else if *waited > AGAIN {
                    *waited = 0;
                    self.want = Some(Want::Pause);
                }
            }
            Feed::Waiting(waited) => {
                if !silent && self.want.is_none() {
                    deck.loading = false;
                    deck.push(x);
                    self.feed = Feed::Run;
                } else if self.want.is_none() {
                    *waited += 1;
                    if *waited > PLAY_AGAIN {
                        *waited = 0;
                        self.want = Some(Want::Play);
                    }
                }
            }
            Feed::Joining { got, waited } => {
                if got.is_empty() && silent {
                    *waited += 1;
                    if *waited > 2 * AGAIN {
                        *waited = 0;
                        self.want = Some(Want::Resume);
                    }
                    return;
                }
                got.push(x);
                if got.len() == FADE_IN + MATCH {
                    let clean = got.split_off(FADE_IN);
                    self.join(&clean);
                }
            }
            Feed::Repeating(left) => {
                *left -= 1;
                if *left == 0 {
                    self.go_on();
                }
            }
        }
    }

    fn go_on(&mut self) {
        let deck = &mut self.decks[self.live];
        (deck.end, deck.loading, deck.whole) = (None, false, false);
        deck.ring = deck.ring.filter(|r| !r.held);
        self.feed = Feed::Run;
    }

    fn join(&mut self, clean: &[Frame]) {
        let deck = &mut self.decks[self.live];
        let cut = deck.clean_end();
        let expected = (deck.player_at + FADE_IN).saturating_sub(REWIND);
        let miss = |at: usize, step: usize| -> f32 {
            let pairs = clean.iter().enumerate().step_by(step).map(|(i, x)| (x[0], deck.tape.at((at + i) as isize)[0]));
            let (off, all) = pairs.fold((0., 1e-9), |(off, all), (a, b)| (off + (a - b) * (a - b), all + a * a));
            off / all
        };
        let near = expected.saturating_sub(SEARCH)..(expected + SEARCH).min(cut.saturating_sub(MATCH));
        let best = near.map(|at| (at, miss(at, MATCH / 96))).min_by(|a, b| a.1.total_cmp(&b.1));
        let known = best.map(|(at, _)| at).filter(|at| miss(*at, 1) < 0.1);
        deck.back_to(cut);
        match known.map(|at| cut - at - MATCH).filter(|left| *left > 0) {
            Some(left) => self.feed = Feed::Repeating(left),
            None => {
                if known.is_none() {
                    clean.iter().for_each(|x| deck.push(*x));
                }
                self.go_on();
            }
        }
    }

    fn apart(&self, deck: usize) -> f64 {
        let (this, other) = (&self.decks[deck], &self.decks[1 - deck]);
        let whole = this.beat() / other.beat() * other.speed;
        let k = whole / fold(whole);
        if k >= 1. { wrap(other.beats() - this.beats() * k) / k } else { wrap(other.beats() / k - this.beats()) }
    }

    fn follow(&mut self) {
        for deck in 0..2 {
            if !self.decks[deck].sync || !self.decks[deck].tempo.found || !self.decks[1 - deck].tempo.found {
                continue;
            }
            let other = &self.decks[1 - deck];
            let speed = fold(self.decks[deck].beat() / other.beat() * other.speed).clamp(SPEEDS.0, SPEEDS.1);
            let together = self.decks.iter().all(|d| d.play && d.grab.is_none()) && !self.brake;
            let off = self.apart(deck);
            let d = &mut self.decks[deck];
            d.speed = speed;
            d.pull = if together { (off * d.beat() / (0.8 * SR)).clamp(-0.04, 0.04) } else { 0. };
        }
    }

    pub fn begins_at(&mut self, deck: usize, seconds: f32) {
        let d = &mut self.decks[deck];
        d.tape_from = f64::from(seconds) * SR;
        d.played = d.pos + d.tape_from;
    }

    pub fn comes_from(&mut self, deck: usize, seconds: f32) -> f64 {
        let ms = f64::from(seconds) * 1000.;
        self.begins_at(deck, seconds - (REWIND_MS / 1000. - (FADE_IN + RESUMED - REWIND) as f64 / SR) as f32);
        self.feed = Feed::Fetching;
        ms
    }

    pub fn start_at(&mut self, deck: usize, seconds: f32) {
        let d = &mut self.decks[deck];
        let start = f64::from(seconds) * SR - d.tape_from;
        if start > d.tape.oldest() as f64 && start < d.limit() - EDGE {
            (d.pos, d.played) = (start, start + d.tape_from);
        }
    }

    pub fn set_cues(&mut self, deck: usize, cues: &[f32]) {
        let d = &mut self.decks[deck];
        d.cues = std::array::from_fn(|i| cues.get(i).map(|c| f64::from(*c) * SR - d.tape_from));
    }

    pub fn heard(&self, deck: usize) -> (Option<f32>, &[u8]) {
        let d = &self.decks[deck];
        (d.tempo.found.then_some(d.tempo.beat), &d.heard)
    }

    pub fn play_script(&mut self, deck: usize, script: Script) {
        let d = &mut self.decks[deck];
        let done = script.steps.partition_point(|(at, _)| *at < d.time());
        for (knob, points) in &script.lines {
            if let Some(v) = value_at(points, d.time()) {
                d.turn_knob(*knob, v);
            }
        }
        d.script = Some((script, done));
    }

    pub fn mix_into(&mut self, to: usize, at: f32, begin: f32, shape: Option<Shape>) {
        self.slide = None;
        self.mix = Some(Mix { to, at, shape, begin, beats: -1., since: None });
    }

    pub fn take_over(&mut self) {
        if self.mix.take().is_some()
            && let Some([left, right]) = self.volumes.take()
        {
            self.fade = right / (left + right).max(0.01);
        }
        self.levels = [0.; Pad::ALL.len()];
        self.decks.iter_mut().for_each(|d| {
            d.script = None;
            (d.grab, d.rest) = if d.drag.take().is_some() { (None, 0.) } else { (d.grab, 0.) };
        });
        if self.slow > 0. {
            (self.slow, self.brake) = (0., false);
        }
    }

    pub fn effects(&mut self, params: &Params) -> Params {
        self.pads = params.pads;
        let mut p = *params;
        for (i, level) in self.levels.into_iter().enumerate() {
            p.levels[i] = p.levels[i].max(level);
        }
        p
    }

    pub fn take_pads(&mut self) -> impl Iterator<Item = (usize, bool)> + use<> {
        std::mem::take(&mut self.set_pads).into_iter().enumerate().filter_map(|(i, on)| on.map(|on| (i, on)))
    }

    fn follow_script(&mut self, deck: usize, passed: f64) {
        let d = &mut self.decks[deck];
        let Some((script, mut next)) = d.script.take() else { return };
        if let Some(since) = d.drag {
            let Some((_, Step::Scratch(moves))) = script.steps.get(next - 1) else { return };
            let now = since + passed / SR;
            let over = moves.last().is_none_or(|(at, _)| now > f64::from(*at));
            let goal = value_at(moves, now as f32).filter(|_| !over).map(f64::from);
            d.drag = (!over).then_some(now);
            d.script = Some((script, next));
            self.scratch(deck, goal);
            return;
        }
        if d.rest > 0. {
            d.rest -= passed / SR;
            d.play = d.rest <= 0.;
        }
        let time = d.time();
        if d.play {
            for (knob, points) in &script.lines {
                if let Some(v) = value_at(points, time).filter(|_| *knob != Knob::Speed || !d.sync) {
                    d.turn_knob(*knob, v);
                }
            }
        }
        let main = self.main() == deck;
        if let Some(v) = value_at(&script.fade, time).filter(|_| main && self.volumes.is_none()) {
            self.fade = if deck == 0 { v } else { 1. - v };
        }
        while let Some((at, step)) = script.steps.get(next).filter(|(at, _)| *at <= time) {
            next += 1;
            let d = &mut self.decks[deck];
            match step {
                Step::Loop(beats) => d.set_loop(*beats),
                Step::Jump(to) => {
                    let to = f64::from(*to) * SR + f64::from(time - at) * SR - d.tape_from;
                    if to >= d.tape.oldest() as f64 && to <= d.limit() - EDGE {
                        d.ring = None;
                        d.hop(to);
                    }
                }
                Step::Match(on) if *on != d.sync => self.toggle_sync(deck),
                Step::Lock(on) => d.lock = *on,
                Step::Pad(pad, on) => self.set_pads[usize::from(*pad)] = Some(*on),
                Step::Rest(seconds) => (d.play, d.rest) = (false, f64::from(*seconds)),
                Step::Brake(seconds) => (self.brake, self.slow) = (true, f64::from(*seconds)),
                Step::Scratch(_) => {
                    d.drag = Some(0.);
                    self.scratch(deck, Some(0.));
                    break;
                }
                Step::Match(_) | Step::Load | Step::Next => {}
            }
        }
        self.decks[deck].script = Some((script, next));
    }

    pub fn record(&mut self) {
        self.recorder = Some(Recorder::new(self.decks.each_ref().map(|d| d.number)));
    }

    pub(super) fn whose(&self, deck: usize) -> (u32, f32, f32) {
        let d = &self.decks[deck];
        (d.number, d.time(), ((d.pos + d.tape_from) / SR) as f32)
    }

    pub(super) fn hands(&self, deck: usize) -> Hands {
        let d = &self.decks[deck];
        Hands {
            knobs: Knob::ALL.map(|k| d.knob(k)),
            play: d.play && d.tape.head > 0,
            sync: d.sync,
            lock: d.lock,
            beats: d.ring.filter(|r| !r.held).map_or(0, |r| r.beats),
        }
    }

    pub(super) fn hopped(&self, deck: usize) -> Option<(f32, f32)> {
        self.decks[deck].jumped.map(|(to, at)| ((to / SR) as f32, (at / SR) as f32))
    }

    pub(super) fn grabbed(&self, deck: usize) -> Option<f32> {
        self.decks[deck].grab.map(|(from, goal)| ((goal - from) / SR) as f32)
    }

    pub(super) fn fade(&self) -> f32 {
        self.fade
    }

    pub(super) fn braking(&self) -> bool {
        self.brake
    }

    pub(super) fn pads_on(&self) -> [bool; Pad::ALL.len()] {
        self.pads
    }

    pub(super) fn main(&self) -> usize {
        let [a, b] = &self.decks;
        match (a.play && a.tape.head > 0, b.play && b.tape.head > 0) {
            (true, false) => 0,
            (false, true) => 1,
            _ => usize::from(self.first_is_newer()),
        }
    }

    fn first_is_newer(&self) -> bool {
        self.decks[0].number > self.decks[1].number && self.decks[1].tape.head > 0
    }

    fn go_over(&mut self) {
        let Some(mut m) = self.mix.take() else { return };
        let (from, to) = (&self.decks[1 - m.to], &self.decks[m.to]);
        let Some(since) = m.since else {
            let late = f64::from(from.time() - m.at) * SR / from.beat();
            let before = std::mem::replace(&mut m.beats, late);
            let on_time = late >= 0. && (before < 0. || (late / PHRASE).floor() > (before / PHRASE).floor() || !from.play || from.rate == 0.);
            if on_time && to.ready() {
                self.begin(&mut m);
            }
            self.mix = Some(m);
            return;
        };
        let beat = (to.played - since) / to.beat();
        let Some(shape) = &m.shape else {
            let over = !from.play || self.fade == m.to as f32;
            if over { self.end_mix(m.to) } else { self.mix = Some(m) }
            return;
        };
        let beat = beat as f32;
        for knob in Knob::ALL {
            for (deck, what) in [(1 - m.to, What::Out(knob)), (m.to, What::In(knob))] {
                match shape.at(what, beat) {
                    Some(v) if knob == Knob::Volume => self.volumes.get_or_insert([1.; 2])[deck] = v,
                    Some(v) => self.decks[deck].turn_knob(knob, v),
                    None => {}
                }
            }
        }
        for pad in Pad::ALL {
            self.levels[pad as usize] = shape.at(What::All(pad), beat).unwrap_or(0.);
        }
        if let Some([left, right]) = self.volumes {
            self.fade = right / (left + right).max(0.01);
        }
        if beat >= shape.beats { self.end_mix(m.to) } else { self.mix = Some(m) }
    }

    fn begin(&mut self, m: &mut Mix) {
        let from = &self.decks[1 - m.to];
        let to = &self.decks[m.to];
        let speed = fold(to.beat() / from.beat() * from.speed);
        let found = to.tempo.found && from.tempo.found && from.play;
        let near = if m.shape.is_some() { (speed - 1.).abs() <= MATCHES } else { (speed / to.speed - 1.).abs() < 0.015 };
        self.start_at(m.to, m.begin);
        let from = &mut self.decks[1 - m.to];
        from.played -= (m.beats / PHRASE).floor().max(0.) * PHRASE * from.beat();
        from.sync = false;
        (self.decks[m.to].sync, self.decks[m.to].pull) = (found && near, 0.);
        self.follow();
        self.set_play(m.to, true);
        if m.shape.is_some() {
            self.volumes = Some([self.fade == 1., self.fade == 0.].map(|silent| if silent { 0. } else { 1. }));
        }
        m.since = Some(self.decks[m.to].played);
    }

    fn end_mix(&mut self, to: usize) {
        let from = &mut self.decks[1 - to];
        (from.play, from.ring, from.script, from.no_bass) = (false, None, None, false);
        (from.tones, from.turn) = ([0.; 3], 0.);
        let on = &mut self.decks[to];
        (on.sync, on.pull) = (false, 0.);
        on.ease = !on.script.as_ref().is_some_and(|(s, _)| s.lines.iter().any(|(k, _)| *k == Knob::Speed));
        self.fade = to as f32;
        (self.volumes, self.levels) = (None, [0.; Pad::ALL.len()]);
    }

    pub fn block(&mut self) {
        let passed = self.at.elapsed().as_secs_f64().min(0.1) * SR;
        self.block_after(passed);
    }

    pub(crate) fn block_after(&mut self, passed: f64) {
        self.at = std::time::Instant::now();
        if self.slow > 0. {
            self.slow -= passed / SR;
            self.brake = self.slow > 0.;
        }
        self.go_over();
        (0..2).for_each(|deck| self.follow_script(deck, passed));
        for d in self.decks.iter_mut().filter(|d| d.ease) {
            d.speed += (1. - d.speed).clamp(-EASE, EASE);
            d.ease = d.speed != 1.;
        }
        self.follow();
        if let Some(mut recorder) = self.recorder.take() {
            recorder.note(self, passed / SR);
            self.recorder = Some(recorder);
        }
        self.decks.iter_mut().for_each(|d| d.jumped = None);
        let deck = &self.decks[self.live];
        let (lead, over) = (deck.lead(), deck.whole && !deck.play);
        match self.feed {
            _ if self.want.is_none() && self.needs_the_player() => self.hand_over(),
            Feed::Run if lead > MOST => self.stop_for(Then::Rest),
            Feed::Stopped if lead < LOW && !over && self.want.is_none() => self.listen(),
            _ => {}
        }
    }

    pub fn run(&mut self, x: Frame) -> Frame {
        let taped = self.taped;
        self.feed(x.map(|v| if taped > 0. { v / taped } else { 0. }));
        if let Some((to, step)) = self.slide {
            self.fade += (to - self.fade).clamp(-step, step);
            if self.fade == to {
                self.slide = None;
            }
        }
        let sides = self.volumes.unwrap_or([1. - self.fade, self.fade]).map(|v| (v * std::f32::consts::FRAC_PI_2).sin());
        let brake = self.brake;
        let mut sum = [0.; 2];
        self.phones = [0.; 2];
        for ((deck, gain), side) in self.decks.iter_mut().zip(&mut self.gains).zip(sides) {
            let (y, g) = (deck.next(brake), gain.to(side * deck.volume));
            sum = std::array::from_fn(|c| sum[c] + y[c] * g);
            if deck.ahead {
                self.phones = std::array::from_fn(|c| self.phones[c] + y[c]);
            }
        }
        sum
    }

    pub fn phones_loud(&self) -> Frame {
        self.phones.map(|v| v * self.volume)
    }

    pub fn loud(&mut self, x: Frame) -> Frame {
        let v = self.out.to(1.) * self.volume;
        x.map(|s| s * v)
    }

    pub fn view(&self) -> View {
        let decks = self.decks.each_ref().map(|d| {
            let at = d.pos / BLOCK as f64;
            let first = at.floor() as isize - BEFORE as isize;
            DeckView {
                loading: d.loading,
                loaded: d.tape.head > 0,
                whole: d.whole,
                playing: d.play,
                sync: d.sync,
                speed: d.speed as f32,
                rate: d.rate as f32,
                bpm: d.tempo.found.then(|| (60. * SR / d.beat() * d.speed) as f32),
                beats: d.beats(),
                beat_seconds: if d.tempo.found { d.beat() / SR } else { f64::from(DEFAULT_BEAT) },
                seconds: d.pos / SR,
                lead: (d.lead() / SR) as f32,
                loop_beats: d.ring.map_or(0, |r| r.beats),
                loop_size: d.ring.map_or(d.loop_size, |r| r.beats),
                cues: std::array::from_fn(|i| d.cue(i).map(|c| ((c - d.pos) / SR) as f32)),
                no_bass: d.knob(Knob::Bass) == -1.,
                tones: [Knob::High, Knob::Mid, Knob::Bass].map(|k| d.knob(k)),
                filter: d.turn,
                volume: d.volume,
                lock: d.lock,
                ahead: d.ahead,
                can_hop: [-HOP_BEATS, HOP_BEATS].map(|b| d.can_hop(b)),
                played: d.time(),
                number: d.number,
                level: d.level,
                wave: std::array::from_fn(|i| d.tape.block(first + i as isize)),
                wave_from: at.fract() as f32,
            }
        });
        View { decks, live: self.live, fade: self.fade, sliding: self.slide.is_some() || self.volumes.is_some(), mixing: self.mix.as_ref().map(|m| Mixing { to: m.to, started: m.since.is_some() }), brake: self.brake, at: self.at }
    }
}

fn fold(speed: f64) -> f64 {
    if speed > 1.41 {
        speed / 2.
    } else if speed < 0.71 {
        speed * 2.
    } else {
        speed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::dsp::core_share;

    struct Player {
        song: Box<dyn Fn(usize) -> Frame>,
        at: usize,
        playing: bool,
        gain: f32,
    }

    impl Player {
        fn new(song: impl Fn(usize) -> Frame + 'static) -> Self {
            Self { song: Box::new(song), at: 0, playing: true, gain: 1. }
        }

        fn frame(&mut self) -> Frame {
            let to = if self.playing { 1. } else { 0. };
            self.gain += (to - self.gain).clamp(-1. / 11_000., 1. / 11_000.);
            if self.gain == 0. {
                return [0.; 2];
            }
            let x = (self.song)(self.at).map(|v| v * self.gain);
            self.at += 1;
            x
        }
    }

    fn kicks(bpm: f64) -> impl Fn(usize) -> Frame {
        let gap = 60. / bpm * SR;
        move |n| {
            let t = (n as f64 % gap / SR) as f32;
            let hiss = ((n as u32).wrapping_mul(2_654_435_761) >> 16) as f32 / 65_536. - 0.5;
            [(std::f32::consts::TAU * 60. * t).sin() * (-t * 18.).exp() * 0.7 + hiss * 0.02 + 0.001; 2]
        }
    }

    struct Room {
        booth: Booth,
        player: Player,
        next: Option<Player>,
        fed: usize,
        left: [Option<Player>; 2],
        fetched: Option<usize>,
        seek_from: Option<usize>,
        wants: Vec<Want>,
    }

    impl Room {
        fn new(song: impl Fn(usize) -> Frame + 'static) -> Self {
            Self { booth: Booth::new(true, 100), player: Player::new(song), next: None, fed: 0, left: [None, None], fetched: None, seek_from: None, wants: Vec::new() }
        }

        fn play(&mut self, seconds: f64) -> Vec<Frame> {
            let mut out = Vec::new();
            for n in 0..(seconds * SR) as usize {
                if n % 480 == 0 {
                    self.booth.block_after(480.);
                }
                if n % 1440 == 0
                    && let Some(w) = self.booth.take_want()
                {
                    self.wants.push(w);
                    match w {
                        Want::Pause => self.player.playing = false,
                        Want::Resume => {
                            self.player.at = self.seek_from.take().unwrap_or(self.player.at) - RESUMED;
                            self.player.playing = true;
                        }
                        Want::Play => self.player.playing = true,
                        Want::Load => {
                            let new = self.next.take().unwrap();
                            self.swap(new);
                        }
                        Want::Return => {
                            let song = self.left[self.booth.live].take().unwrap();
                            self.swap(Player { at: 0, playing: true, gain: 1., song: Box::new(|n| [((n * n) as f32 * 0.01).sin() * 0.3 + 0.001; 2]) });
                            self.left[self.fed] = Some(song);
                            self.fetched = Some(RATE / 2);
                        }
                        Want::Close { .. } => {}
                    }
                }
                if let Some(left) = &mut self.fetched {
                    *left = left.saturating_sub(1);
                    if *left == 0 && matches!(self.booth.feed, Feed::Fetching) {
                        self.fetched = None;
                        self.player = self.left[self.fed].take().unwrap();
                        (self.player.playing, self.player.gain) = (true, 1.);
                        self.seek_from = Some(self.player.at);
                        self.booth.fetched();
                    }
                }
                let x = self.player.frame();
                out.push(self.booth.run(x));
            }
            out
        }

        fn swap(&mut self, new: Player) {
            let old = std::mem::replace(&mut self.player, new);
            if self.fetched.take().is_none() {
                let at = self.seek_from.take().unwrap_or(old.at);
                self.left[self.fed] = Some(Player { at, ..old });
            }
            self.fed = self.booth.live;
        }

        fn load(&mut self, deck: usize, bpm: f64) {
            self.next = Some(Player::new(kicks(bpm)));
            self.booth.cue(deck, false);
        }

        fn same_song(&self, deck: usize, bpm: f64) {
            let (tape, song) = (&self.booth.decks[deck].tape, kicks(bpm));
            let last = self.booth.decks[deck].limit() as usize;
            for i in (tape.oldest()..last).step_by(7) {
                assert!((tape.at(i as isize)[0] - song(i)[0]).abs() < 1e-3, "deck {deck}, frame {i} of {last}");
            }
        }
    }

    fn steady(out: &[Frame], beat: f64) {
        let hits = onsets(out);
        assert!(hits.len() as f64 > out.len() as f64 / SR / beat - 3.);
        assert!(hits.windows(2).all(|p| ((p[1] - p[0]) as f64 / SR - beat).abs() < 0.012), "{hits:?}");
    }

    fn level(x: &[Frame]) -> f32 {
        (x.iter().map(|f| f[0] * f[0]).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn onsets(x: &[Frame]) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        for (i, f) in x.iter().enumerate() {
            if f[0].abs() > 0.12 && found.last().is_none_or(|l| i - l > RATE / 5) {
                found.push(i);
            }
        }
        found
    }

    #[test]
    fn the_volume_curve_is_the_players() {
        assert!((loudness(20) / loudness(40) - 0.31623).abs() < 1e-4);
        assert!((loudness(10) / loudness(40) - 0.17783).abs() < 1e-4);
        assert_eq!((loudness(0), loudness(100)), (0., 1.));
    }

    #[test]
    fn the_playing_song_goes_on_when_the_booth_opens() {
        let mut room = Room::new(kicks(120.));
        let out = room.play(3.);
        let song = kicks(120.);
        for (n, x) in out.iter().enumerate().take(3 * RATE).skip(RATE) {
            assert!((x[0] - song(n - 3)[0]).abs() < 1e-3, "frame {n}");
        }
        assert!(room.wants.is_empty());
    }

    #[test]
    fn a_stopped_deck_rests_the_player_and_joins_it_again_without_a_seam() {
        let mut room = Room::new(kicks(97.));
        room.play(5.);
        room.booth.set_play(0, false);
        room.play(40.);
        assert_eq!((room.wants.len(), room.booth.decks[0].lead() > 39. * SR), (0, true), "it loads on while it waits");
        room.booth.song_ends();
        room.play(1.);
        assert_eq!(room.wants, [Want::Pause]);
        let from = room.booth.decks[0].pos.round() as usize;
        room.booth.set_play(0, true);
        room.play(1.);
        assert_eq!(room.wants, [Want::Pause], "there is plenty left to play");
        room.play(30.);
        assert_eq!(room.wants, [Want::Pause, Want::Resume]);
        let song = kicks(97.);
        let tape = &room.booth.decks[0].tape;
        for i in (from.max(tape.oldest())..tape.head).step_by(7) {
            assert!((tape.at(i as isize)[0] - song(i)[0]).abs() < 1e-3, "frame {i} of {}", tape.head);
        }
        assert!(room.booth.decks[0].lead() > 15. * SR);
    }

    #[test]
    fn a_second_song_loads_silently_while_the_first_repeats_its_last_beats() {
        let mut room = Room::new(kicks(120.));
        room.play(20.);
        room.next = Some(Player::new(kicks(126.)));
        room.booth.cue(1, false);
        let out = room.play(12.);
        assert_eq!(room.wants, [Want::Pause, Want::Load]);
        let view = room.booth.view();
        assert_eq!((view.live, view.decks[0].loop_beats, view.decks[1].playing, view.decks[1].loading), (1, 16, false, false));
        assert!((view.decks[0].bpm.unwrap() - 120.).abs() < 0.3 && (view.decks[1].bpm.unwrap() - 126.).abs() < 0.3);
        let hits = onsets(&out);
        assert!(hits.len() >= 22);
        for pair in hits.windows(2) {
            let gap = (pair[1] - pair[0]) as f64 / SR;
            assert!((gap - 0.5).abs() < 0.012, "a beat of {gap}");
        }
    }

    #[test]
    fn a_song_with_some_tape_left_plays_it_out_and_then_repeats() {
        let mut room = Room::new(kicks(120.));
        room.play(20.);
        room.booth.set_play(0, false);
        room.play(3.);
        room.booth.set_play(0, true);
        room.next = Some(Player::new(kicks(126.)));
        room.booth.cue(1, false);
        let out = room.play(12.);
        assert_eq!(room.booth.view().decks[0].loop_beats, 16);
        let hits = onsets(&out);
        assert!(hits.len() >= 22 && hits.windows(2).all(|p| ((p[1] - p[0]) as f64 / SR - 0.5).abs() < 0.012), "{hits:?}");
    }

    #[test]
    fn turning_the_loop_off_never_stops_the_song() {
        for heard in [2., 5., 20.] {
            let mut room = Room::new(kicks(120.));
            room.play(heard);
            room.next = Some(Player::new(kicks(126.)));
            room.booth.cue(1, false);
            room.play(10.);
            let mut went_off = false;
            for press in 0..6 {
                room.booth.toggle_loop(0);
                went_off |= room.booth.view().decks[0].loop_beats == 0;
                let out = room.play(3.);
                assert!(room.booth.view().decks[0].playing && onsets(&out).len() >= 5, "heard {heard} s, press {press}");
            }
            assert!(went_off, "heard {heard} s: the button turns it off");
            while room.booth.view().decks[0].loop_beats > 0 {
                room.booth.toggle_loop(0);
            }
            steady(&room.play(30.), 0.5);
            assert_eq!(room.booth.view().decks[0].loop_beats, 0, "heard {heard} s: the song goes on");
            room.same_song(0, 120.);
        }
    }

    #[test]
    fn the_first_song_goes_on_once_the_second_is_recorded() {
        let mut room = Room::new(kicks(120.));
        room.play(20.);
        room.load(1, 126.);
        let out = room.play(75.);
        steady(&out, 0.5);
        let view = room.booth.view();
        assert_eq!((view.live, view.decks[0].loop_beats, view.decks[0].playing), (0, 0, true));
        assert_eq!(room.wants.iter().filter(|w| **w == Want::Return).count(), 1);
        assert!(view.decks[0].seconds > 50. && view.decks[1].lead > 20.);
        room.same_song(0, 120.);
        room.same_song(1, 126.);
    }

    #[test]
    fn the_next_song_loads_whole_while_a_loaded_one_plays_on() {
        let mut room = Room::new(kicks(120.));
        room.booth.set_play(0, false);
        room.play(100.);
        room.booth.song_ends();
        room.play(1.);
        assert!(room.booth.view().decks[0].whole);
        room.booth.set_play(0, true);
        room.load(1, 126.);
        let out = room.play(70.);
        steady(&out, 0.5);
        let view = room.booth.view();
        assert_eq!((view.live, view.decks[0].loop_beats, view.decks[1].loading), (1, 0, false));
        assert!(view.decks[1].lead > 65., "{}", view.decks[1].lead);
        room.booth.song_ends();
        steady(&room.play(20.), 0.5);
        assert!(room.booth.view().decks[1].whole);
        room.booth.set_play(1, true);
        room.booth.toggle_sync(1);
        room.booth.slide(8);
        room.play(6.);
        room.booth.set_play(0, false);
        room.load(0, 124.);
        steady(&room.play(20.), 0.5);
        let view = room.booth.view();
        assert_eq!((view.live, view.decks[1].loop_beats), (0, 0));
        assert!(view.decks[0].lead > 18.);
        room.same_song(0, 124.);
        room.same_song(1, 126.);
    }

    #[test]
    fn a_song_with_a_head_start_gives_the_player_away_and_gets_it_back_in_time() {
        let mut room = Room::new(kicks(120.));
        room.booth.set_play(0, false);
        room.play(70.);
        room.booth.set_play(0, true);
        room.load(1, 126.);
        steady(&room.play(160.), 0.5);
        let view = room.booth.view();
        assert_eq!((view.live, view.decks[0].loop_beats), (0, 0), "it never had to repeat");
        assert!(view.decks[1].lead > 40., "{}", view.decks[1].lead);
        room.same_song(0, 120.);
        room.same_song(1, 126.);
    }

    #[test]
    fn songs_far_ahead_on_the_tape_still_beat_together() {
        let mut room = Room::new(kicks(120.37));
        room.booth.set_play(0, false);
        room.play(120.);
        room.booth.song_ends();
        room.play(1.);
        room.load(1, 126.61);
        room.play(120.);
        room.booth.set_play(0, true);
        room.play(5.);
        room.booth.toggle_sync(1);
        room.booth.set_play(1, true);
        room.play(20.);
        let [a, b] = [0, 1].map(|deck| {
            let bpm = [120.37, 126.61][deck];
            room.booth.decks[deck].pos / (60. / bpm * SR)
        });
        assert!(wrap(a - b).abs() < 0.04, "{} of a beat apart", wrap(a - b));
    }

    #[test]
    fn closing_goes_back_to_the_song_that_is_heard() {
        let mut room = Room::new(kicks(120.));
        room.booth.set_play(0, false);
        room.play(80.);
        room.booth.set_play(0, true);
        room.load(1, 126.);
        room.play(5.);
        assert!(room.booth.move_by(0, 20.) && !room.booth.move_by(0, 200.));
        assert!((room.booth.view().decks[0].seconds - 25.).abs() < 1.5);
        room.booth.close();
        room.play(1.);
        let Some(Want::Close { deck: 0, lead_ms, play: true }) = room.wants.last().copied() else { panic!("{:?}", room.wants) };
        assert!((lead_ms - 54_000.).abs() < 1500., "{lead_ms}");
    }

    #[test]
    fn a_deck_only_takes_the_memory_its_song_needs() {
        let mut tape = Tape::new();
        assert!(tape.data.is_empty());
        (0..TAPE + 3 * CHUNK).for_each(|i| tape.push([(i % 100) as f32 / 200.; 2]));
        assert_eq!(tape.data.len(), CHUNKS);
        let i = tape.oldest() + 5;
        assert!((tape.at(i as isize)[0] - (i % 100) as f32 / 200.).abs() < 1e-3);
        assert_eq!(tape.at(tape.oldest() as isize - 1), [0.; 2]);
        tape.clear();
        assert!(tape.data.is_empty());
    }

    #[test]
    fn turning_the_loop_off_brings_the_song_back_early() {
        let mut room = Room::new(kicks(120.));
        room.play(20.);
        room.load(1, 126.);
        room.play(12.);
        room.booth.toggle_loop(0);
        assert_eq!(room.booth.view().decks[0].loop_beats, 0);
        let out = room.play(14.);
        steady(&out, 0.5);
        let view = room.booth.view();
        assert_eq!((view.live, view.decks[0].loop_beats), (0, 0));
        room.same_song(0, 120.);
    }

    #[test]
    fn a_loop_the_user_set_stays_until_they_end_it() {
        let mut room = Room::new(kicks(120.));
        room.play(20.);
        room.booth.toggle_loop(0);
        room.load(1, 126.);
        room.play(50.);
        assert_eq!((room.booth.view().live, room.booth.view().decks[0].loop_beats), (0, 4));
        room.booth.decks[0].ring = None;
        steady(&room.play(20.), 0.5);
        assert_eq!(room.booth.view().decks[0].loop_beats, 0);
    }

    #[test]
    fn the_second_song_goes_on_after_the_fader_moves_to_it() {
        let mut room = Room::new(kicks(120.));
        room.play(20.);
        room.load(1, 126.);
        room.play(45.);
        room.booth.set_play(1, true);
        room.play(5.);
        assert_eq!(room.booth.view().live, 0, "the first song is still the one we hear");
        room.booth.slide(4);
        room.play(3.);
        steady(&room.play(60.), 60. / 126.);
        let view = room.booth.view();
        assert_eq!((view.live, view.decks[1].loop_beats), (1, 0));
        assert_eq!(room.wants.iter().filter(|w| **w == Want::Return).count(), 2, "the player does not go back and forth");
        room.same_song(1, 126.);
    }

    fn load_another_after(waits: [f64; 2]) {
        for wait in waits {
            let mut room = Room::new(kicks(120.));
            room.play(20.);
            room.load(1, 126.);
            while !room.wants.contains(&Want::Return) {
                room.play(0.1);
            }
            room.play(wait);
            room.load(1, 100.);
            steady(&room.play(70.), 0.5);
            let view = room.booth.view();
            assert_eq!((view.live, view.decks[0].loop_beats), (0, 0), "after {wait} s");
            room.same_song(0, 120.);
            room.same_song(1, 100.);
        }
    }

    #[test]
    fn loading_another_song_while_one_is_fetched_loses_nothing() {
        load_another_after([0.05, 0.3]);
    }

    #[test]
    fn loading_another_song_while_the_fetched_one_stops_loses_nothing() {
        load_another_after([0.6, 0.9]);
    }

    #[test]
    fn loading_another_song_while_one_is_joined_loses_nothing() {
        load_another_after([1.1, 1.5]);
    }

    #[test]
    fn loading_another_song_while_one_repeats_or_runs_loses_nothing() {
        load_another_after([2.5, 4.]);
    }

    #[test]
    fn matched_songs_beat_together_and_the_fader_changes_over() {
        let mut room = Room::new(kicks(120.));
        room.play(20.);
        room.next = Some(Player::new(kicks(127.)));
        room.booth.cue(1, false);
        room.play(10.3);
        room.booth.toggle_sync(1);
        room.booth.set_play(1, true);
        room.play(3.);
        assert!((room.booth.view().decks[1].bpm.unwrap() - 120.).abs() < 0.2);
        room.booth.set_fade(0.);
        room.play(0.2);
        let a = room.play(4.);
        let first = onsets(&a);
        room.booth.set_fade(1.);
        room.play(1.8);
        let b = room.play(4.);
        let second = onsets(&b);
        let shift = |hits: &[usize]| hits.iter().map(|h| wrap((*h as f64 - hits[0] as f64) / (SR / 2.))).fold(0f64, |m, v| m.max(v.abs()));
        assert!(shift(&first) < 0.03 && shift(&second) < 0.03);
        let apart = wrap((second[0] as f64 + 5.8 * SR - first[0] as f64) / (SR / 2.));
        assert!(apart.abs() < 0.04, "{apart} of a beat apart");
        room.booth.set_fade(1.);
        room.booth.slide(4);
        room.play(2.2);
        assert_eq!(room.booth.view().fade, 0.);
    }

    #[test]
    fn a_cue_point_brings_its_place_back_without_a_click() {
        let mut room = Room::new(|n: usize| [(n as f32 * 0.02).sin() * 0.3; 2]);
        room.play(3.);
        room.booth.press_cue(0, 1);
        let marked = room.booth.decks[0].pos;
        room.play(4.);
        assert!((room.booth.view().decks[0].cues[1].unwrap() + 4.).abs() < 0.01);
        room.booth.press_cue(0, 1);
        assert_eq!(room.booth.decks[0].pos, marked);
        let out = room.play(1.);
        assert!(out.windows(2).all(|w| (w[1][0] - w[0][0]).abs() < 0.02), "no jump in the sound");
        room.booth.set_play(0, false);
        room.play(1.);
        room.booth.press_cue(0, 1);
        assert!(room.booth.view().decks[0].playing, "a cue starts a stopped song");
        room.booth.clear_cue(0, 1);
        assert_eq!(room.booth.view().decks[0].cues, [None; CUES]);
        room.booth.press_cue(0, 2);
        room.play(90.);
        assert!(room.booth.view().decks[0].cues[2].is_some_and(|c| c < -85.), "the whole song stays on the deck");
    }

    #[test]
    fn cutting_the_bass_leaves_the_rest() {
        let tone = |hz: f64| move |n: usize| [((n as f64 * hz / SR * std::f64::consts::TAU).sin() * 0.3) as f32; 2];
        for (hz, left) in [(50., 0.0..0.12), (3000., 0.95..1.05)] {
            let mut room = Room::new(tone(hz));
            room.play(2.);
            let before = level(&room.play(1.));
            room.booth.toggle_bass(0);
            room.play(0.5);
            let after = level(&room.play(1.)) / before;
            assert!(left.contains(&after), "{hz} Hz: {after}");
            room.booth.toggle_bass(0);
            room.play(0.5);
            assert!((level(&room.play(1.)) / before - 1.).abs() < 0.02);
        }
    }

    fn hum(hz: f64) -> impl Fn(usize) -> Frame {
        move |n| [((n as f64 * hz / SR * std::f64::consts::TAU).sin() * 0.3) as f32; 2]
    }

    #[test]
    fn a_set_mixes_two_songs_on_the_beat_by_itself() {
        use super::super::script::Style;
        for (bpm, follows) in [(125., true), (150., false)] {
            let mut room = Room::new(kicks(120.));
            room.play(12.);
            room.load(1, bpm);
            room.booth.mix_into(1, 20., 0., Some(Style::BassSwap.shape(16)));
            let mut out = room.play(12.);
            let mixing = room.booth.view();
            assert_eq!(mixing.mixing, Some(Mixing { to: 1, started: true }));
            assert_eq!((mixing.decks[1].playing, mixing.decks[1].sync), (true, follows));
            out.extend(room.play(12.));
            let view = room.booth.view();
            assert_eq!((view.mixing, view.fade, view.decks[0].playing, view.decks[1].playing, view.decks[1].sync), (None, 1., false, true, false));
            assert_eq!(view.decks[1].tones, [0.; 3]);
            if follows {
                steady(&out[..16 * RATE], 0.5);
            }
            room.play(30.);
            assert_eq!(room.booth.view().decks[1].speed, 1.);
            assert_eq!(room.booth.view().live, 1);
            room.same_song(1, bpm);
        }
    }

    #[test]
    fn touching_a_deck_ends_the_automatic_mix_where_it_is() {
        use super::super::script::Style;
        let mut room = Room::new(kicks(120.));
        room.play(12.);
        room.load(1, 124.);
        room.booth.mix_into(1, 20., 0., Some(Style::Blend.shape(32)));
        while !room.booth.view().mixing.is_some_and(|m| m.started) {
            room.play(0.5);
        }
        room.play(8.);
        let before = room.booth.view().fade;
        room.booth.take_over();
        room.play(2.);
        let view = room.booth.view();
        assert!(view.mixing.is_none() && (0.4..0.6).contains(&view.fade) && (view.fade - before).abs() < 0.01, "{before} {}", view.fade);
        assert!(view.decks.iter().all(|d| d.playing));
    }

    #[test]
    fn the_pitch_can_stay_when_the_speed_changes() {
        let pitch = |out: &[Frame]| out.windows(2).filter(|w| w[0][0] < 0. && w[1][0] >= 0.).count() as f64 / (out.len() as f64 / SR);
        for speed in [0.85, 1.08] {
            let mut room = Room::new(hum(440.));
            room.booth.set_speed(0, 0.8);
            room.play(6.);
            room.booth.set_speed(0, speed);
            room.play(0.5);
            assert!((pitch(&room.play(1.)) - 440. * speed).abs() < 3.);
            room.booth.toggle_lock(0);
            room.play(0.5);
            let out = room.play(1.);
            assert!((pitch(&out) - 440.).abs() < 6., "{}", pitch(&out));
            assert!(out.windows(2).all(|w| (w[1][0] - w[0][0]).abs() < 0.03), "no clicks");
        }
    }

    #[test]
    fn each_tone_knob_moves_its_own_part() {
        for (knob, hz, other) in [(Knob::Bass, 60., 6000.), (Knob::Mid, 700., 60.), (Knob::High, 9000., 60.)] {
            for (hz, turn, left) in [(hz, -1., 0.0..0.1), (hz, 1., 1.8..2.1), (other, -1., 0.9..1.1)] {
                let mut room = Room::new(hum(hz));
                room.play(1.);
                let before = level(&room.play(0.5));
                room.booth.turn_knob(0, knob, turn);
                room.play(0.5);
                let now = level(&room.play(0.5)) / before;
                assert!(left.contains(&now), "{knob:?} {turn} at {hz} Hz: {now}");
            }
        }
    }

    #[test]
    fn a_jump_moves_whole_beats_and_only_inside_the_recording() {
        let mut room = Room::new(kicks(120.));
        room.play(12.);
        assert_eq!(room.booth.view().decks[0].can_hop, [true, false]);
        let (pos, beats) = (room.booth.decks[0].pos, room.booth.decks[0].beats());
        room.booth.jump(0, HOP_BEATS);
        assert_eq!(room.booth.decks[0].pos, pos);
        room.booth.jump(0, -HOP_BEATS);
        assert!((beats - room.booth.decks[0].beats() - HOP_BEATS).abs() < 1e-6);
        assert!(room.booth.view().decks[0].can_hop[1]);
        steady(&room.play(4.), 0.5);
    }

    #[test]
    fn headphones_hear_a_deck_the_room_does_not() {
        let mut room = Room::new(hum(300.));
        room.play(1.);
        room.booth.set_fade(1.);
        room.booth.toggle_ahead(0);
        room.play(0.5);
        let mut heard = (0f32, 0f32);
        for _ in 0..RATE / 10 {
            let x = room.player.frame();
            let y = room.booth.run(x);
            heard = (heard.0.max(y[0].abs()), heard.1.max(room.booth.phones[0].abs()));
        }
        assert!(heard.0 < 1e-3 && heard.1 > 0.25, "{heard:?}");
    }

    #[test]
    fn a_recorded_mix_plays_again_the_same_way() {
        let mut room = Room::new(kicks(120.));
        room.booth.record();
        room.play(9.);
        room.booth.set_filter(0, 0.4);
        room.play(1.);
        room.booth.toggle_loop(0);
        room.play(4.1);
        room.booth.toggle_loop(0);
        room.booth.set_filter(0, 0.);
        room.booth.scratch(0, Some(0.));
        room.booth.scratch(0, Some(-0.3));
        room.play(0.3);
        room.booth.scratch(0, None);
        room.play(1.);
        room.load(1, 126.);
        room.play(9.);
        room.booth.toggle_sync(1);
        room.booth.set_play(1, true);
        room.play(1.);
        room.booth.slide(8);
        room.play(6.);
        room.booth.set_play(0, false);
        room.booth.set_filter(1, -0.5);
        room.play(3.);
        let takes = room.booth.recorder.take().unwrap().finish();
        assert_eq!(takes.len(), 2);
        let kinds: Vec<_> = takes[0].script.steps.iter().map(|(_, s)| std::mem::discriminant(s)).collect();
        let expect = [Step::Loop(4), Step::Loop(0), Step::Scratch(vec![]), Step::Load, Step::Next].map(|s| std::mem::discriminant(&s));
        assert_eq!(kinds, expect, "{:?}", takes[0].script.steps);
        assert!(takes[0].script.fade.len() < 12 && takes[0].script.lines.len() == 1, "{:?}", takes[0].script);

        let mut again = Room::new(kicks(120.));
        let [first, second] = [0, 1].map(|i| takes[i].script.clone());
        again.booth.play_script(0, first.clone());
        again.play(9.5);
        assert!((again.booth.view().decks[0].filter - 0.4).abs() < 0.02);
        again.play(1.5);
        assert_eq!((again.booth.view().decks[0].loop_beats, again.booth.view().decks[0].filter > 0.38), (4, true));
        while again.booth.view().decks[0].played < first.first(&Step::Load).unwrap() {
            again.play(0.05);
        }
        assert_eq!(again.booth.view().decks[0].filter, 0.);
        again.load(1, 126.);
        while again.booth.view().decks[1].loading || again.booth.view().live == 0 {
            again.play(0.05);
        }
        again.booth.play_script(1, second);
        again.booth.mix_into(1, first.first(&Step::Next).unwrap(), takes[1].begin, None);
        let out = again.play(22.);
        steady(&out[RATE..], 0.5);
        let view = again.booth.view();
        assert_eq!((view.mixing, view.fade, view.decks[0].playing, view.decks[1].playing), (None, 1., false, true));
        assert!((view.decks[1].filter + 0.5).abs() < 0.02, "{}", view.decks[1].filter);
    }

    #[test]
    fn speed_scratch_brake_and_loop_stay_on_the_tape() {
        let mut room = Room::new(kicks(120.));
        room.play(6.);
        room.booth.set_speed(0, 1.4);
        room.play(1.);
        assert!(room.booth.decks[0].rate < 1.01, "a song playing as it arrives has nothing to run ahead into");
        room.booth.toggle_loop(0);
        let loops = [true, true, false, false, false, false].map(|longer| {
            room.booth.resize_loop(0, longer);
            room.booth.view().decks[0].loop_beats
        });
        assert_eq!(loops, [8, 8, 4, 2, 1, 1], "sixteen beats are longer than what was heard so far");
        room.booth.toggle_loop(0);
        assert_eq!((room.booth.view().decks[0].loop_beats, room.booth.view().decks[0].loop_size), (0, 1));
        room.booth.set_speed(0, 0.8);
        room.play(2.);
        assert!(room.booth.view().decks[0].lead > 0.35);
        let before = room.booth.decks[0].pos;
        room.booth.scratch(0, Some(0.));
        room.booth.scratch(0, Some(-1.));
        room.play(0.4);
        assert!((room.booth.decks[0].pos - (before - SR)).abs() < 100.);
        room.booth.scratch(0, Some(-500.));
        room.play(2.);
        room.booth.scratch(0, None);
        room.booth.set_brake(true);
        room.play(3.);
        assert!(level(&room.play(0.2)) < 1e-3);
        room.booth.set_brake(false);
        room.play(1.);
        assert!(room.play(2.).iter().flatten().all(|v| v.is_finite() && v.abs() < 1.5));
    }

    #[test]
    fn closing_says_how_far_behind_the_player_we_are() {
        let mut room = Room::new(kicks(120.));
        room.play(4.);
        room.booth.set_play(0, false);
        room.play(3.);
        room.booth.set_play(0, true);
        room.play(1.);
        room.booth.close();
        room.play(1.);
        let Some(Want::Close { deck: 0, lead_ms, play }) = room.wants.last().copied() else { panic!("{:?}", room.wants) };
        assert!(play && (lead_ms - 3000.).abs() < 350., "{lead_ms}");
    }

    #[test]
    fn two_decks_are_far_faster_than_the_music() {
        let mut room = Room::new(|_| [0.1; 2]);
        room.booth.set_speed(0, 0.93);
        room.booth.set_filter(0, 0.4);
        let share = core_share(2., || {
            for _ in 0..2 * RATE {
                std::hint::black_box(room.booth.run([0.1; 2]));
            }
        });
        println!("two decks use {:.1} % of one core", share * 100.);
        assert!(share < 0.6);
    }
}
