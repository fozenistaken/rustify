use std::f32::consts::{PI, TAU};

pub const RATE: usize = 48_000;
pub const BANDS: [f32; 10] = [31., 62., 125., 250., 500., 1000., 2000., 4000., 8000., 16_000.];
pub const EQ_MAX: f32 = 12.;
pub const BARS: usize = 40;

const SR: f32 = RATE as f32;
const OPEN: f32 = 19_000.;
const CLOSED: f32 = 20.;
const STEP: usize = 16;
pub(super) const HOP: usize = 256;
pub(super) const TEMPO_HOPS: usize = 8 * RATE / HOP;
const TEMPO_LEAST: usize = 4 * RATE / HOP;
pub(super) const DEFAULT_BEAT: f32 = 0.5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pad {
    Underwater,
    Echo,
    Reverb,
    Loop,
    Phone,
    Crush,
}

impl Pad {
    pub const ALL: [Pad; 6] = [Pad::Underwater, Pad::Echo, Pad::Reverb, Pad::Loop, Pad::Phone, Pad::Crush];

    pub const fn name(self) -> &'static str {
        match self {
            Pad::Underwater => "Underwater",
            Pad::Echo => "Echo",
            Pad::Reverb => "Reverb",
            Pad::Loop => "Stutter",
            Pad::Phone => "Phone",
            Pad::Crush => "Crush",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Pad::Underwater => "underwater",
            Pad::Echo => "echo",
            Pad::Reverb => "reverb",
            Pad::Loop => "stutter",
            Pad::Phone => "phone",
            Pad::Crush => "crush",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Params {
    pub pads: [bool; 6],
    pub filter: f32,
    pub eq: [f32; BANDS.len()],
    pub levels: [f32; 6],
}

impl Params {
    pub fn on(&self, pad: Pad) -> bool {
        self.pads[pad as usize]
    }

    fn level(&self, pad: Pad) -> f32 {
        if self.on(pad) { 1. } else { self.levels[pad as usize] }
    }

    pub fn active(&self) -> bool {
        self.pads.contains(&true) || self.filter != 0. || self.eq.iter().chain(&self.levels).any(|g| *g != 0.)
    }
}

pub(super) type Frame = [f32; 2];

pub(super) fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(super) struct Glide {
    pub(super) now: f32,
    rate: f32,
}

impl Glide {
    pub(super) fn new(now: f32, ms: f32) -> Self {
        Self { now, rate: 1. - (-1000. / (ms * SR)).exp() }
    }

    pub(super) fn to(&mut self, target: f32) -> f32 {
        let next = self.now + (target - self.now) * self.rate;
        let arrived = next == self.now || (next - target).abs() < 1e-4;
        self.now = if arrived { target } else { next };
        self.now
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Svf {
    a: [f32; 3],
    k: f32,
    s: [Frame; 2],
}

impl Svf {
    pub(super) fn new(hz: f32, q: f32) -> Self {
        let mut f = Self::default();
        f.tune(hz, q);
        f
    }

    fn tune(&mut self, hz: f32, q: f32) {
        let g = (PI * hz.clamp(10., OPEN) / SR).tan();
        self.k = 1. / q;
        let a1 = 1. / (1. + g * (g + self.k));
        self.a = [a1, g * a1, g * g * a1];
    }

    pub(super) fn run(&mut self, x: f32, ch: usize) -> (f32, f32, f32) {
        let [a1, a2, a3] = self.a;
        let v3 = x - self.s[1][ch];
        let band = a1 * self.s[0][ch] + a2 * v3;
        let low = self.s[1][ch] + a2 * self.s[0][ch] + a3 * v3;
        self.s[0][ch] = 2. * band - self.s[0][ch];
        self.s[1][ch] = 2. * low - self.s[1][ch];
        (low, band, x - self.k * band - low)
    }

    pub(super) fn low(&mut self, x: Frame) -> Frame {
        [self.run(x[0], 0).0, self.run(x[1], 1).0]
    }

    pub(super) fn high(&mut self, x: Frame) -> Frame {
        [self.run(x[0], 0).2, self.run(x[1], 1).2]
    }
}

struct Sweep {
    rest: f32,
    pitch: Glide,
    stages: [Svf; 2],
    q: f32,
    high: bool,
    tick: usize,
}

impl Sweep {
    fn new(high: bool, q: f32, ms: f32) -> Self {
        let rest = if high { CLOSED } else { OPEN };
        Self { rest, pitch: Glide::new(rest.ln(), ms), stages: [Svf::new(rest, q); 2], q, high, tick: 0 }
    }

    fn run(&mut self, x: Frame, target: Option<f32>) -> Frame {
        let pitch = self.pitch.to(target.unwrap_or(self.rest).ln());
        if target.is_none() && pitch == self.rest.ln() {
            self.stages.iter_mut().for_each(|s| s.s = Default::default());
            return x;
        }
        if self.tick.is_multiple_of(STEP) {
            self.stages.iter_mut().for_each(|s| s.tune(pitch.exp(), self.q));
        }
        self.tick = self.tick.wrapping_add(1);
        let high = self.high;
        self.stages.iter_mut().fold(x, |x, s| if high { s.high(x) } else { s.low(x) })
    }
}

pub(super) struct Filter {
    low: Sweep,
    high: Sweep,
}

impl Filter {
    pub(super) fn new() -> Self {
        Self { low: Sweep::new(false, 0.9, 25.), high: Sweep::new(true, 0.9, 25.) }
    }

    pub(super) fn run(&mut self, x: Frame, turn: f32) -> Frame {
        let y = self.low.run(x, (turn < 0.).then(|| OPEN * (110. / OPEN).powf(-turn)));
        self.high.run(y, (turn > 0.).then(|| CLOSED * (6500. / CLOSED).powf(turn)))
    }
}

#[derive(Clone, Copy, Default)]
struct Bell {
    c: [f32; 5],
    s: [Frame; 2],
}

impl Bell {
    fn tune(&mut self, hz: f32, db: f32) {
        let (a, w) = (10f32.powf(db / 40.), TAU * hz / SR);
        let alpha = w.sin() / 2.;
        let a0 = 1. + alpha / a;
        self.c = [(1. + alpha * a) / a0, -2. * w.cos() / a0, (1. - alpha * a) / a0, -2. * w.cos() / a0, (1. - alpha / a) / a0];
    }

    fn run(&mut self, x: Frame) -> Frame {
        let c = self.c;
        std::array::from_fn(|ch| {
            let y = c[0] * x[ch] + self.s[0][ch];
            self.s[0][ch] = c[1] * x[ch] - c[3] * y + self.s[1][ch];
            self.s[1][ch] = c[2] * x[ch] - c[4] * y;
            y
        })
    }
}

pub(super) struct Tone {
    gains: [Glide; 3],
    wet: Glide,
    low: [Svf; 2],
    rest: [Svf; 2],
    mid: [Svf; 2],
    high: [Svf; 2],
    level: Svf,
}

const SPLIT: (f32, f32) = (200., 2500.);
const Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

impl Tone {
    pub(super) fn new() -> Self {
        let pair = |hz: f32| [Svf::new(hz, Q); 2];
        Self {
            gains: std::array::from_fn(|_| Glide::new(1., 12.)),
            wet: Glide::new(0., 12.),
            low: pair(SPLIT.0),
            rest: pair(SPLIT.0),
            mid: pair(SPLIT.1),
            high: pair(SPLIT.1),
            level: Svf::new(SPLIT.1, Q),
        }
    }

    pub(super) fn run(&mut self, x: Frame, turns: [f32; 3]) -> Frame {
        let wet = self.wet.to(if turns == [0.; 3] { 0. } else { 1. });
        if wet == 0. {
            return x;
        }
        let [high, mid, low] = std::array::from_fn(|i| {
            let turn = turns[i];
            self.gains[i].to(if turn < 0. { (1. + turn).powi(2) } else { 1. + turn })
        });
        let bass = self.low.iter_mut().fold(x, |x, s| s.low(x));
        let bass: Frame = std::array::from_fn(|c| {
            let (l, b, h) = self.level.run(bass[c], c);
            l - self.level.k * b + h
        });
        let rest = self.rest.iter_mut().fold(x, |x, s| s.high(x));
        let middle = self.mid.iter_mut().fold(rest, |x, s| s.low(x));
        let top = self.high.iter_mut().fold(rest, |x, s| s.high(x));
        std::array::from_fn(|c| mix(x[c], bass[c] * low + middle[c] * mid + top[c] * high, wet))
    }
}

struct Ring {
    data: Vec<Frame>,
    at: usize,
}

impl Ring {
    fn new(seconds: usize) -> Self {
        Self { data: vec![[0.; 2]; seconds * RATE], at: 0 }
    }

    fn push(&mut self, x: Frame) {
        self.data[self.at] = x;
        self.at = (self.at + 1) % self.data.len();
    }

    fn back(&self, frames: usize) -> Frame {
        self.data[(self.at + self.data.len() - frames) % self.data.len()]
    }
}

struct Looper {
    tape: Ring,
    len: usize,
    played: usize,
    wet: Glide,
}

const SEAM: usize = RATE / 200;

impl Looper {
    fn run(&mut self, x: Frame, beats: f32, beat: f32) -> Frame {
        let on = beats > 0.;
        let wet = self.wet.to(if on { 1. } else { 0. });
        if on && self.len == 0 {
            self.len = (beat * beats * SR) as usize;
            self.played = 0;
        }
        if self.len == 0 {
            self.tape.push(x);
            return x;
        }
        if !on && wet == 0. {
            self.len = 0;
            self.tape.push(x);
            return x;
        }
        let at = self.played % self.len;
        self.played += 1;
        let mut y = self.tape.back(self.len - at);
        if at + SEAM > self.len {
            let before = self.tape.back(2 * self.len - at);
            let t = (at + SEAM - self.len) as f32 / SEAM as f32;
            y = std::array::from_fn(|c| mix(y[c], before[c], t));
        }
        std::array::from_fn(|c| mix(x[c], y[c], wet))
    }
}

struct Echo {
    line: Ring,
    send: Glide,
    time: Glide,
    tone: Svf,
    quiet: usize,
}

impl Echo {
    fn run(&mut self, x: Frame, level: f32, beat: f32) -> Frame {
        let send = self.send.to(0.75 * level);
        let time = self.time.to(beat * 0.75 * SR);
        if send == 0. && self.quiet > self.line.data.len() {
            return x;
        }
        let (whole, part) = (time as usize, time.fract());
        let (a, b) = (self.line.back(whole), self.line.back(whole + 1));
        let tail = self.tone.low([mix(a[0], b[0], part), mix(a[1], b[1], part)]);
        self.line.push([x[0] * send + tail[1] * 0.6, x[1] * send * 0.4 + tail[0] * 0.6]);
        self.quiet = if send > 0. || tail[0].abs() + tail[1].abs() > 1e-5 { 0 } else { self.quiet + 1 };
        [x[0] + tail[0], x[1] + tail[1]]
    }
}

struct Comb {
    data: Vec<f32>,
    at: usize,
    low: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self { data: vec![0.; len], at: 0, low: 0. }
    }

    fn comb(&mut self, x: f32) -> f32 {
        let y = self.data[self.at];
        self.low = mix(y, self.low, 0.25);
        self.data[self.at] = x + self.low * 0.88;
        self.at = (self.at + 1) % self.data.len();
        y
    }

    fn pass(&mut self, x: f32) -> f32 {
        let y = self.data[self.at];
        self.data[self.at] = x + y * 0.5;
        self.at = (self.at + 1) % self.data.len();
        y - x
    }
}

const COMBS: [usize; 8] = [1215, 1293, 1390, 1476, 1548, 1623, 1695, 1760];
const PASSES: [usize; 4] = [605, 480, 371, 245];
const SPREAD: usize = 25;

struct Reverb {
    combs: [Vec<Comb>; 2],
    passes: [Vec<Comb>; 2],
    send: Glide,
    quiet: usize,
}

impl Reverb {
    fn new() -> Self {
        let bank = |sizes: &[usize]| [0, SPREAD].map(|extra| sizes.iter().map(|n| Comb::new(n + extra)).collect());
        Self { combs: bank(&COMBS), passes: bank(&PASSES), send: Glide::new(0., 30.), quiet: RATE }
    }

    fn run(&mut self, x: Frame, send: f32) -> Frame {
        let send = self.send.to(send);
        if send == 0. && self.quiet >= RATE {
            return x;
        }
        let feed = (x[0] + x[1]) * 0.03 * send;
        let tail: Frame = std::array::from_fn(|c| {
            let sum = self.combs[c].iter_mut().map(|f| f.comb(feed)).sum();
            self.passes[c].iter_mut().fold(sum, |x, f| f.pass(x))
        });
        self.quiet = if send > 0. || tail[0].abs() + tail[1].abs() > 1e-5 { 0 } else { self.quiet + 1 };
        [x[0] * (1. - send * 0.3) + tail[0], x[1] * (1. - send * 0.3) + tail[1]]
    }
}

pub(super) struct Tempo {
    low: Svf,
    energy: f32,
    last: f32,
    count: usize,
    hits: Vec<f32>,
    doubts: u8,
    pub(super) beat: f32,
    pub(super) anchor: f64,
    pub(super) found: bool,
}

fn peak(best: usize, score: impl Fn(usize) -> f32) -> f32 {
    let (a, b, c) = (score(best - 1), score(best), score(best + 1));
    let bend = a - 2. * b + c;
    best as f32 + if bend.abs() > 1e-12 { ((a - c) / (2. * bend)).clamp(-0.5, 0.5) } else { 0. }
}

impl Tempo {
    pub(super) fn new() -> Self {
        Self {
            low: Svf::new(130., 0.7),
            energy: 0.,
            last: 0.,
            count: 0,
            hits: Vec::new(),
            doubts: 0,
            beat: DEFAULT_BEAT,
            anchor: 0.,
            found: false,
        }
    }

    pub(super) fn hear(&mut self, x: Frame) {
        let y = self.low.run((x[0] + x[1]) / 2., 0).0;
        self.energy += y * y;
        self.count += 1;
        if !self.count.is_multiple_of(HOP) {
            return;
        }
        let level = self.energy.sqrt();
        self.hits.push((level - self.last).max(0.));
        (self.last, self.energy) = (level, 0.);
        if self.hits.len() > TEMPO_HOPS {
            self.hits.remove(0);
        }
        if self.hits.len() > TEMPO_LEAST && (self.count / HOP).is_multiple_of(RATE / HOP) {
            self.measure();
        }
    }

    pub(super) fn rewind(&mut self, to: usize) {
        let extra = (self.count / HOP).saturating_sub(to / HOP);
        self.hits.truncate(self.hits.len().saturating_sub(extra));
        (self.count, self.energy) = (to, 0.);
    }

    fn measure(&mut self) {
        let mean = self.hits.iter().sum::<f32>() / self.hits.len() as f32;
        let hits: Vec<f32> = self.hits.iter().map(|h| h - mean).collect();
        let room = hits.len() * 3 / 4;
        let scores: Vec<f32> = (0..=room + 1).map(|lag| hits.iter().zip(&hits[lag..]).map(|(a, b)| a * b).sum::<f32>() / (hits.len() - lag) as f32).collect();
        let score = |lag: f32| mix(scores[lag as usize], scores[lag as usize + 1], lag.fract());
        let agree = |len: f32, beats: &[f32]| beats.iter().map(|b| b * len).filter(|lag| *lag <= room as f32).map(score).sum::<f32>();
        let per_hop = HOP as f32 / SR;
        let (shortest, longest) = (60. / 170. / per_hop, 60. / 80. / per_hop);
        let near = |len: f32| (-((len * per_hop / DEFAULT_BEAT).log2() / 0.7).powi(2)).exp();
        let best_of = |from: f32, to: f32, steps: usize, worth: &dyn Fn(f32) -> f32| {
            (0..=steps).map(|i| mix(from, to, i as f32 / steps as f32)).max_by(|a, b| worth(*a).total_cmp(&worth(*b))).unwrap_or(from)
        };
        let mut len = best_of(shortest, longest, ((longest - shortest) * 4.) as usize, &|len| agree(len, &[1., 2., 3., 4.]) * near(len));
        let clearest = [1., 2., 4.].map(|beats| agree(len, &[beats])).into_iter().fold(0., f32::max);
        if scores[0] < 1e-9 || clearest < scores[0] * 0.15 {
            return;
        }
        if 4.1 * len < room as f32 {
            len = best_of(len * 0.98, len * 1.02, 40, &|len| agree(len, &[4.]));
        }
        let beat = len * per_hop;
        if self.found && (beat / self.beat - 1.).abs() > 0.03 && self.doubts < 3 {
            self.doubts += 1;
            return;
        }
        (self.doubts, self.beat) = (0, beat);
        self.lay_grid(len);
    }

    fn lay_grid(&mut self, len: f32) {
        let hits = &self.hits;
        let sum = |half: usize| -> f32 {
            let steps = (0..).map(|k| half as f32 / 2. + k as f32 * len).take_while(|at| *at + 1. < hits.len() as f32);
            steps.map(|at| mix(hits[at as usize], hits[at as usize + 1], at.fract())).sum()
        };
        let first = (self.count / HOP - hits.len()) as f64;
        let halves = (len * 2.) as usize;
        let best_of = |range: std::ops::Range<usize>| range.max_by(|a, b| sum(a % halves).total_cmp(&sum(b % halves)));
        let Some(mut best) = best_of(0..halves) else { return };
        if self.found {
            let old = (self.anchor / HOP as f64 - first).rem_euclid(f64::from(len)) * 2.;
            let near = best_of(halves + old as usize - 5..halves + old as usize + 7).map_or(best, |n| n % halves);
            if sum(near) * 1.3 > sum(best) {
                best = near;
            }
        }
        let fine = peak(best + halves, |half| sum(half % halves)) - halves as f32;
        self.anchor = (first + f64::from(fine) / 2.) * HOP as f64;
        self.found = true;
    }
}

pub struct Rack {
    tempo: Tempo,
    looper: Looper,
    eq: [(Bell, Glide); BANDS.len()],
    filter: Filter,
    dive: Sweep,
    wobble: f32,
    phone: (Svf, Svf, Glide),
    crush: (Frame, f32, Glide),
    echo: Echo,
    reverb: Reverb,
    limit: f32,
    bars: [(Svf, f32); BARS],
}

fn bar_hz(i: usize) -> f32 {
    45. * (14_000f32 / 45.).powf(i as f32 / (BARS - 1) as f32)
}

impl Rack {
    pub fn new() -> Self {
        Self {
            tempo: Tempo::new(),
            looper: Looper { tape: Ring::new(3), len: 0, played: 0, wet: Glide::new(0., 2.) },
            eq: std::array::from_fn(|_| (Bell::default(), Glide::new(0., 30.))),
            filter: Filter::new(),
            dive: Sweep::new(false, 0.75, 90.),
            wobble: 0.,
            phone: (Svf::new(450., 0.8), Svf::new(2800., 0.9), Glide::new(0., 15.)),
            crush: ([0.; 2], 0., Glide::new(0., 15.)),
            echo: Echo { line: Ring::new(2), send: Glide::new(0., 15.), time: Glide::new(DEFAULT_BEAT * 0.75 * SR, 120.), tone: Svf::new(3200., 0.7), quiet: usize::MAX / 2 },
            reverb: Reverb::new(),
            limit: 1.,
            bars: std::array::from_fn(|i| (Svf::new(bar_hz(i), 6.), 0.)),
        }
    }

    pub fn bars(&self) -> [f32; BARS] {
        self.bars.map(|(_, level)| ((20. * (level + 1e-6).log10() + 54.) / 48.).clamp(0., 1.))
    }

    pub fn run(&mut self, x: Frame, p: &Params) -> Frame {
        self.tempo.hear(x);
        let beat = self.tempo.beat;
        let mut y = self.looper.run(x, p.level(Pad::Loop), beat);
        for ((bell, glide), (hz, want)) in self.eq.iter_mut().zip(BANDS.iter().zip(p.eq)) {
            let before = glide.now;
            let db = glide.to(want);
            if db == 0. {
                bell.s = Default::default();
                continue;
            }
            if db != before {
                bell.tune(*hz, db);
            }
            y = bell.run(y);
        }
        y = self.filter.run(y, p.filter);
        self.wobble = (self.wobble + 0.35 / SR).fract();
        let under = p.level(Pad::Underwater);
        let depth = || OPEN * (430. / OPEN).powf(under) * (1. + 0.18 * under * (self.wobble * TAU).sin());
        y = self.dive.run(y, (under > 0.).then(depth));
        y = self.phone(y, p.level(Pad::Phone));
        y = self.crush(y, p.level(Pad::Crush));
        y = self.echo.run(y, p.level(Pad::Echo), beat);
        y = self.reverb.run(y, p.level(Pad::Reverb).max(0.35 * under));
        self.finish(y)
    }

    fn phone(&mut self, x: Frame, level: f32) -> Frame {
        let wet = self.phone.2.to(level);
        if wet == 0. {
            return x;
        }
        let mono = (x[0] + x[1]) / 2.;
        let y = (self.phone.1.low(self.phone.0.high([mono; 2]))[0] * 3.).tanh() * 0.6;
        [mix(x[0], y, wet), mix(x[1], y, wet)]
    }

    fn crush(&mut self, x: Frame, level: f32) -> Frame {
        const HOLD_RATE: f32 = 7000.;
        const LEVELS: f32 = 24.;
        let (held, clock, wet) = &mut self.crush;
        let wet = wet.to(level);
        if wet == 0. {
            return x;
        }
        *clock += HOLD_RATE / SR;
        if *clock >= 1. {
            *clock -= 1.;
            *held = x.map(|v| (v * LEVELS).round() / LEVELS);
        }
        std::array::from_fn(|c| mix(x[c], held[c], wet))
    }

    fn finish(&mut self, x: Frame) -> Frame {
        const CEILING: f32 = 0.98;
        let peak = x[0].abs().max(x[1].abs());
        let want = if peak > 1. { CEILING / peak } else { 1. };
        self.limit = if want < self.limit { want } else { (self.limit + (1. - self.limit) * 0.0002).min(1.) };
        if self.limit > 0.9999 {
            self.limit = 1.;
        }
        let y = x.map(|v| if v.is_finite() { (v * self.limit).clamp(-1., 1.) } else { 0. });
        let mono = (y[0] + y[1]) / 2.;
        for (filter, level) in &mut self.bars {
            let band = (filter.run(mono, 0).1 * filter.k).abs();
            *level = if band > *level { mix(*level, band, 0.02) } else { *level * 0.9998 };
        }
        y
    }
}

#[cfg(test)]
pub(super) fn core_share(seconds: f32, mut run: impl FnMut()) -> f32 {
    let mut once = || {
        let t = std::time::Instant::now();
        run();
        t.elapsed().as_secs_f32() / seconds
    };
    (0..5).map(|_| once()).fold(f32::MAX, f32::min)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, seconds: f32) -> Vec<Frame> {
        (0..(seconds * SR) as usize).map(|n| [(TAU * hz * n as f32 / SR).sin() * 0.4; 2]).collect()
    }

    fn play(rack: &mut Rack, sound: &[Frame], p: &Params) -> Vec<Frame> {
        sound.iter().map(|x| rack.run(*x, p)).collect()
    }

    fn level(sound: &[Frame]) -> f32 {
        let half = &sound[sound.len() / 2..];
        (half.iter().map(|x| x[0] * x[0]).sum::<f32>() / half.len() as f32).sqrt()
    }

    fn with(pad: Pad) -> Params {
        let mut p = Params::default();
        p.pads[pad as usize] = true;
        p
    }

    fn change_db(hz: f32, p: &Params) -> f32 {
        let sound = tone(hz, 1.);
        20. * (level(&play(&mut Rack::new(), &sound, p)) / level(&sound)).log10()
    }

    #[test]
    fn with_nothing_on_the_sound_is_untouched() {
        let sound = tone(700., 0.5);
        assert_eq!(play(&mut Rack::new(), &sound, &Params::default()), sound);
    }

    #[test]
    fn every_effect_leaves_no_trace_once_it_has_faded() {
        for pad in Pad::ALL {
            let mut rack = Rack::new();
            play(&mut rack, &tone(300., 0.5), &with(pad));
            play(&mut rack, &vec![[0.; 2]; 15 * RATE], &Params::default());
            let sound = tone(700., 0.2);
            assert!(play(&mut rack, &sound, &Params::default()) == sound, "{pad:?}");
        }
    }

    #[test]
    fn an_effect_can_be_used_a_little() {
        let mut half = Params::default();
        half.levels[Pad::Underwater as usize] = 0.5;
        let (some, all) = (change_db(6000., &half), change_db(6000., &with(Pad::Underwater)));
        assert!((-30. ..-6.).contains(&some) && all < some - 20., "{some} {all}");
        let mut rack = Rack::new();
        play(&mut rack, &kicks(120., 9.), &Params::default());
        let mut quick = Params::default();
        quick.levels[Pad::Loop as usize] = 0.25;
        play(&mut rack, &[[0.; 2]; 100], &quick);
        assert!((rack.looper.len as i32 - RATE as i32 / 8).abs() < 100);
    }

    #[test]
    fn underwater_and_the_filter_cut_the_right_side() {
        assert!(change_db(6000., &with(Pad::Underwater)) < -40.);
        assert!(change_db(100., &with(Pad::Underwater)) > -4.);
        let at = |filter| Params { filter, ..Default::default() };
        assert!(change_db(5000., &at(-0.7)) < -30. && change_db(60., &at(-0.7)) > -3.);
        assert!(change_db(60., &at(0.7)) < -30. && change_db(8000., &at(0.7)) > -3.);
    }

    #[test]
    fn each_equalizer_band_reaches_its_level() {
        for (i, hz) in BANDS.into_iter().enumerate() {
            for db in [-12., 6.] {
                let mut p = Params::default();
                p.eq[i] = db;
                assert!((change_db(hz, &p) - db).abs() < 0.5, "{hz} Hz at {db} dB");
            }
        }
    }

    #[test]
    fn echo_and_reverb_ring_on_after_the_pad_is_released() {
        for pad in [Pad::Echo, Pad::Reverb] {
            let mut rack = Rack::new();
            play(&mut rack, &tone(500., 0.5), &with(pad));
            let tail = play(&mut rack, &vec![[0.; 2]; RATE / 2], &Params::default());
            assert!(level(&tail) > 0.003, "{pad:?} {}", level(&tail));
        }
    }

    fn kicks(bpm: f32, seconds: f32) -> Vec<Frame> {
        let gap = (60. / bpm * SR) as usize;
        (0..(seconds * SR) as usize)
            .map(|n| {
                let t = (n % gap) as f32 / SR;
                [(TAU * 60. * t).sin() * (-t * 18.).exp() * 0.8; 2]
            })
            .collect()
    }

    #[test]
    fn the_beat_is_found_and_the_loop_repeats_it() {
        for bpm in [90., 129., 150.] {
            let mut rack = Rack::new();
            play(&mut rack, &kicks(bpm, 9.), &Params::default());
            let found = 60. / rack.tempo.beat;
            assert!((found - bpm).abs() < 1., "{bpm} heard as {found}");
            let looped = play(&mut rack, &vec![[0.; 2]; 2 * RATE], &with(Pad::Loop));
            let len = rack.looper.len;
            let (a, b) = (&looped[RATE / 10..RATE / 10 + len / 2], &looped[RATE / 10 + len..RATE / 10 + len + len / 2]);
            assert_eq!(a, b);
            assert!(level(&looped) > 0.05);
        }
    }

    #[test]
    fn everything_at_once_stays_inside_the_limit() {
        let p = Params { pads: [true; 6], filter: -0.3, eq: [EQ_MAX; BANDS.len()], levels: [0.; 6] };
        let loud: Vec<Frame> = tone(80., 3.).iter().map(|x| [x[0] * 2.5, -x[1] * 2.5]).collect();
        for p in [p, Params { pads: [false; 6], ..p }] {
            let out = play(&mut Rack::new(), &loud, &p);
            assert!(out.iter().flatten().all(|v| v.is_finite() && v.abs() <= 1.));
        }
        let mut rack = Rack::new();
        rack.run([f32::NAN; 2], &Params::default());
        assert!(rack.run([0.1; 2], &Params::default())[0].is_finite());
    }

    #[test]
    fn the_rack_is_far_faster_than_the_music() {
        let p = Params { pads: [true; 6], filter: 0.2, eq: [3.; BANDS.len()], levels: [0.; 6] };
        let sound = tone(200., 2.);
        let share = core_share(2., || drop(play(&mut Rack::new(), &sound, &p)));
        println!("the rack uses {:.1} % of one core", share * 100.);
        assert!(share < 0.8);
    }
}
