use std::f64::consts::PI;

use super::dsp::{Frame, RATE};

const TAPS: usize = 48;
const PHASES: usize = 512;
const PASS: f64 = 0.96;
const CENTRE: usize = TAPS / 2 - 1;

pub struct Resampler {
    step: f64,
    at: f64,
    held: [Frame; TAPS],
    table: Vec<[f32; TAPS]>,
}

impl Resampler {
    pub fn from(rate: f64) -> Self {
        let cut = PASS * (RATE as f64 / rate).min(1.);
        let weight = |t: f64| {
            let sinc = if t == 0. { 1. } else { (PI * cut * t).sin() / (PI * cut * t) };
            let x = (t / (TAPS / 2) as f64).clamp(-1., 1.) * PI;
            sinc * (0.42 + 0.5 * x.cos() + 0.08 * (2. * x).cos())
        };
        let table = (0..=PHASES)
            .map(|p| {
                let row: [f64; TAPS] = std::array::from_fn(|j| weight(j as f64 - CENTRE as f64 - p as f64 / PHASES as f64));
                let all: f64 = row.iter().sum();
                row.map(|w| (w / all) as f32)
            })
            .collect();
        Self { step: rate / RATE as f64, at: 0., held: [[0.; 2]; TAPS], table }
    }

    pub fn push(&mut self, x: Frame, out: &mut Vec<Frame>) {
        if self.step == 1. {
            out.push(x);
            return;
        }
        self.held.copy_within(1.., 0);
        self.held[TAPS - 1] = x;
        while self.at < 1. {
            let phase = self.at * PHASES as f64;
            let (row, t) = (phase as usize, phase.fract() as f32);
            let mut y = [0.; 2];
            for ((x, a), b) in self.held.iter().zip(&self.table[row]).zip(&self.table[row + 1]) {
                let w = a + (b - a) * t;
                y = [y[0] + x[0] * w, y[1] + x[1] * w];
            }
            out.push(y);
            self.at += self.step;
        }
        self.at -= 1.;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: f64, hz: f64) -> Vec<Frame> {
        let mut r = Resampler::from(rate);
        let mut out = Vec::new();
        (0..rate as usize).for_each(|n| r.push([(n as f64 * hz / rate * 2. * PI).sin() as f32; 2], &mut out));
        out
    }

    #[test]
    fn a_tone_keeps_its_pitch_and_loudness_from_every_rate() {
        for rate in [44_100., 48_000., 88_200., 96_000., 192_000.] {
            for hz in [100., 1000., 10_000.] {
                let out = tone(rate, hz);
                assert!(out.len().abs_diff(RATE) <= 1, "{rate}: {}", out.len());
                let part = &out[RATE / 4..RATE * 3 / 4];
                let (mut s, mut c, mut all) = (0., 0., 0.);
                for (n, x) in part.iter().enumerate() {
                    let (at, v) = (n as f64 * hz / RATE as f64 * 2. * PI, f64::from(x[0]));
                    (s, c, all) = (s + v * at.sin(), c + v * at.cos(), all + v * v);
                }
                let half = part.len() as f64 / 2.;
                let level = (s * s + c * c).sqrt() / half;
                let rest = ((all - level * level * half).max(0.) / half).sqrt();
                assert!((level - 1.).abs() < 0.01, "{rate} {hz}: {level}");
                assert!(rest < 0.001, "{rate} {hz}: {rest}");
            }
        }
    }

    #[test]
    fn sound_too_high_to_keep_does_not_fold_back() {
        let out = tone(96_000., 30_000.);
        assert!(out[RATE / 4..].iter().all(|x| x[0].abs() < 0.01));
    }
}
