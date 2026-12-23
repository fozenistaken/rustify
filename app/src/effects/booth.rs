use super::dsp::{DEFAULT_BEAT, Filter, Frame, Glide, RATE, Svf, Tempo, mix};

const SR: f64 = RATE as f64;
const BLOCK: usize = 1024;
const BLOCKS: usize = 2112;
const TAPE: usize = BLOCK * BLOCKS;
const LOUDEST: f32 = 26_000.;
const FULL: f64 = 26. * SR;
const LOW: f64 = 22. * SR;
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
const EDGE: f64 = 3.;

pub const REWIND_MS: f64 = 2000.;
const REWIND: usize = 2 * RATE;
const RESUMED: usize = RATE * 2195 / 1000;
pub const COLUMNS: usize = 256;
pub const BEFORE: usize = 96;
pub const BLOCK_SECONDS: f64 = BLOCK as f64 / SR;
const LOOPS: (u8, u8, u8) = (1, 4, 16);
pub const CUES: usize = 3;
const BASS: f32 = 180.;
pub const SPEEDS: (f64, f64) = (0.5, 1.5);

pub fn loudness(volume: u8) -> f32 {
    if volume == 0 { 0. } else { 10f32.powf((f32::from(volume) - 100.) / 40.) }
}

struct Tape {
    data: Vec<[i16; 2]>,
    loud: Vec<[u8; 2]>,
    head: usize,
    peak: [f32; 2],
    bass: Svf,
}

impl Tape {
    fn new() -> Self {
        Self { data: vec![[0; 2]; TAPE], loud: vec![[0; 2]; BLOCKS], head: 0, peak: [0.; 2], bass: Svf::new(150., 0.7) }
    }

    fn push(&mut self, x: Frame) {
        self.data[self.head % TAPE] = x.map(|v| (v * LOUDEST) as i16);
        let mono = (x[0] + x[1]) / 2.;
        let bass = self.bass.run(mono, 0).0;
        self.peak = [self.peak[0].max(mono.abs()), self.peak[1].max(bass.abs())];
        self.head += 1;
        if self.head.is_multiple_of(BLOCK) {
            self.loud[(self.head / BLOCK - 1) % BLOCKS] = self.peak.map(|v| (v.sqrt() * 255.) as u8);
            self.peak = [0.; 2];
        }
    }

    fn oldest(&self) -> usize {
        self.head.saturating_sub(TAPE - BLOCK)
    }

    fn at(&self, i: isize) -> Frame {
        if i < self.oldest() as isize || i >= self.head as isize { [0.; 2] } else { self.data[i as usize % TAPE].map(|v| f32::from(v) / LOUDEST) }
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

#[derive(Clone, Copy)]
struct Ring {
    end: f64,
    len: f64,
    beats: u8,
    held: bool,
}

struct Deck {
    tape: Tape,
    tempo: Tempo,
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
    above_bass: Svf,
    thin: Glide,
    level: f32,
}

impl Deck {
    fn new() -> Self {
        Self {
            tape: Tape::new(),
            tempo: Tempo::new(),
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
            above_bass: Svf::new(BASS, 0.7),
            thin: Glide::new(0., 12.),
            level: 0.,
        }
    }

    fn clear(&mut self, play: bool) {
        self.tape.head = 0;
        self.tempo = Tempo::new();
        (self.pos, self.rate, self.speed, self.pull) = (0., 0., 1., 0.);
        (self.play, self.loading) = (play, true);
        (self.ring, self.grab, self.end) = (None, None, None);
        (self.cues, self.left) = ([None; CUES], None);
        self.unused = !play;
    }

    fn push(&mut self, x: Frame) {
        self.tape.push(x);
        self.tempo.hear(x);
    }

    fn beat(&self) -> f64 {
        f64::from(self.tempo.beat) * SR
    }

    fn beats(&self) -> f64 {
        (self.pos - self.tempo.anchor) / self.beat()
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
        self.cues[cue].filter(|at| *at >= self.tape.oldest() as f64)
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
        self.pos += self.rate;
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
        let thin = self.thin.to(if self.no_bass { 1. } else { 0. });
        let high = [self.above_bass.run(y[0], 0).2, self.above_bass.run(y[1], 1).2];
        let y: Frame = std::array::from_fn(|c| mix(y[c], high[c], thin));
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
    Close { lead_ms: f64, play: bool },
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
    pub filter: f32,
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
    pub brake: bool,
    pub at: std::time::Instant,
}

impl View {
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
        (d.speed, d.sync, d.pull) = (speed.clamp(SPEEDS.0, SPEEDS.1), false, 0.);
    }

    pub fn set_filter(&mut self, deck: usize, turn: f32) {
        self.decks[deck].turn = turn;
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
        d.left = Some((d.pos, SEAM));
        (d.pos, d.ring) = (to, None);
        if !d.play {
            self.set_play(deck, true);
        }
    }

    pub fn clear_cue(&mut self, deck: usize, cue: usize) {
        self.decks[deck].cues[cue] = None;
    }

    pub fn toggle_bass(&mut self, deck: usize) {
        self.decks[deck].no_bass ^= true;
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
        if other.end.is_none() || !other.play || other.lead() >= LOW || !(resting || matches!(self.feed, Feed::Run)) {
            return false;
        }
        let side = if self.live == 0 { 1. - self.fade } else { self.fade };
        let idle = !live.play || side <= 0.;
        idle && (resting || !live.unused) || self.asked && live.lead() >= SPARE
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
                self.decks[deck].clear(play);
                if self.match_new {
                    (self.decks[deck].sync, self.decks[1 - deck].sync) = (true, false);
                }
                self.live = deck;
                self.feed = Feed::Waiting(0);
                self.want = Some(Want::Load);
            }
            Then::Close => {
                self.feed = Feed::Closed;
                let lead = self.decks[self.live].lead();
                self.want = Some(Want::Close { lead_ms: (lead - EDGE).max(0.) / SR * 1000., play: self.decks.iter().any(|d| d.play) });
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
        (deck.end, deck.loading) = (None, false);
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
        deck.tape.head = cut;
        deck.tempo.rewind(cut);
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

    pub fn block(&mut self) {
        self.at = std::time::Instant::now();
        self.follow();
        let lead = self.decks[self.live].lead();
        match self.feed {
            _ if self.want.is_none() && self.needs_the_player() => self.hand_over(),
            Feed::Run if lead > FULL => self.stop_for(Then::Rest),
            Feed::Stopped if lead < LOW && self.want.is_none() => self.listen(),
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
        let turn = self.fade * std::f32::consts::FRAC_PI_2;
        let brake = self.brake;
        let mut sum = [0.; 2];
        for ((deck, gain), want) in self.decks.iter_mut().zip(&mut self.gains).zip([turn.cos(), turn.sin()]) {
            let (y, g) = (deck.next(brake), gain.to(want));
            sum = std::array::from_fn(|c| sum[c] + y[c] * g);
        }
        sum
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
                playing: d.play,
                sync: d.sync,
                speed: d.speed as f32,
                rate: d.rate as f32,
                bpm: d.tempo.found.then(|| (60. / f64::from(d.tempo.beat) * d.speed) as f32),
                beats: d.beats(),
                beat_seconds: if d.tempo.found { f64::from(d.tempo.beat) } else { f64::from(DEFAULT_BEAT) },
                seconds: d.pos / SR,
                lead: (d.lead() / SR) as f32,
                loop_beats: d.ring.map_or(0, |r| r.beats),
                loop_size: d.ring.map_or(d.loop_size, |r| r.beats),
                cues: std::array::from_fn(|i| d.cue(i).map(|c| ((c - d.pos) / SR) as f32)),
                no_bass: d.no_bass,
                filter: d.turn,
                level: d.level,
                wave: std::array::from_fn(|i| d.tape.block(first + i as isize)),
                wave_from: at.fract() as f32,
            }
        });
        View { decks, live: self.live, fade: self.fade, sliding: self.slide.is_some(), brake: self.brake, at: self.at }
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
                    self.booth.block();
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
        assert_eq!(room.wants, [Want::Pause]);
        let from = room.booth.decks[0].pos.round() as usize;
        room.booth.set_play(0, true);
        room.play(1.);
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
        let hum = |n: usize| [(n as f32 * 0.02).sin() * 0.3; 2];
        let mut room = Room::new(hum);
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
        assert_eq!(room.booth.view().decks[0].cues[2], None, "it goes when the recording no longer holds it");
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
        let Some(Want::Close { lead_ms, play }) = room.wants.last().copied() else { panic!("{:?}", room.wants) };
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
