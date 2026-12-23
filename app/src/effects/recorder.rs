use super::booth::Booth;
use super::script::{Knob, Points, Script, Step};

const LEAST: f32 = 0.004;
const HAND: f32 = 0.03;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Hands {
    pub knobs: [f32; Knob::ALL.len()],
    pub play: bool,
    pub sync: bool,
    pub lock: bool,
    pub beats: u8,
}

#[derive(Clone, Default, Debug)]
pub struct Take {
    pub number: u32,
    pub begin: f32,
    pub script: Script,
}

struct Song {
    take: Take,
    was: Hands,
    now: f32,
    shift: f32,
    rest: Option<usize>,
    grab: Option<(usize, f32)>,
}

impl Song {
    fn step(&mut self, step: Step) -> usize {
        self.take.script.steps.push((self.now, step));
        self.take.script.steps.len() - 1
    }

    fn longer(&mut self, at: usize, by: f32) {
        if let (_, Step::Rest(held) | Step::Brake(held)) = &mut self.take.script.steps[at] {
            *held += by;
        }
    }

    fn end(mut self) -> Take {
        if let Some(at) = self.rest {
            self.take.script.steps.remove(at);
        }
        self.take.script.thin_out();
        self.take
    }
}

pub struct Recorder {
    songs: [Option<Song>; 2],
    numbers: [u32; 2],
    done: Vec<Take>,
    fade: Option<(u32, f32)>,
    brake: Option<(usize, usize)>,
    pads: [bool; 6],
}

fn mark(points: &mut Points, at: f32, was: f32, now: f32) {
    if points.last().is_none_or(|(t, _)| at - t > 0.05) {
        points.push(((at - 0.01).max(0.), was));
    }
    points.push((at, now));
}

impl Recorder {
    pub fn new(numbers: [u32; 2]) -> Self {
        Self { songs: [None, None], numbers, done: Vec::new(), fade: None, brake: None, pads: [false; 6] }
    }

    pub fn finish(mut self) -> Vec<Take> {
        self.done.extend(self.songs.into_iter().flatten().map(Song::end));
        self.done.sort_by_key(|t| t.number);
        self.done
    }

    pub(super) fn note(&mut self, b: &Booth, passed: f64) {
        let passed = passed as f32;
        for deck in 0..2 {
            let (number, time, place) = b.whose(deck);
            if self.songs[deck].as_ref().is_some_and(|s| s.take.number != number) {
                self.done.extend(self.songs[deck].take().map(Song::end));
                self.brake = self.brake.filter(|(d, _)| *d != deck);
            }
            if std::mem::replace(&mut self.numbers[deck], number) != number
                && let Some(other) = &mut self.songs[1 - deck]
            {
                other.step(Step::Load);
            }
            let hands = b.hands(deck);
            if self.songs[deck].is_none() && hands.play {
                let was = Hands { knobs: Knob::ALL.map(Knob::rest), play: true, sync: false, lock: false, beats: 0 };
                let take = Take { number, begin: place, ..Default::default() };
                self.songs[deck] = Some(Song { take, was, now: place, shift: place - time, rest: None, grab: None });
            }
            let Some(song) = &mut self.songs[deck] else { continue };
            song.now = time + song.shift;
            song.hear(b, deck, hands, passed);
        }
        if let [Some(a), Some(b)] = &mut self.songs {
            let older = if a.take.number < b.take.number { a } else { b };
            if older.take.script.first(&Step::Next).is_none() {
                older.step(Step::Next);
            }
        }
        self.shared(b, passed);
    }

    fn shared(&mut self, b: &Booth, passed: f32) {
        let main = b.main();
        let fade = if main == 0 { b.fade() } else { 1. - b.fade() };
        if let Some(song) = &mut self.songs[main] {
            let before = self.fade.filter(|(number, _)| *number == song.take.number).map(|(_, v)| v);
            if before.is_none_or(|v| (v - fade).abs() > LEAST || v != fade && (fade == 0. || fade == 1.)) {
                mark(&mut song.take.script.fade, song.now, before.unwrap_or(fade), fade);
                self.fade = Some((song.take.number, fade));
            }
            for (pad, on) in b.pads_on().into_iter().enumerate() {
                if std::mem::replace(&mut self.pads[pad], on) != on {
                    song.step(Step::Pad(pad as u8, on));
                }
            }
            if b.braking() && self.brake.is_none() {
                self.brake = Some((main, song.step(Step::Brake(0.))));
            }
        }
        match self.brake {
            Some((deck, at)) if b.braking() => self.songs[deck].iter_mut().for_each(|s| s.longer(at, passed)),
            _ => self.brake = None,
        }
    }
}

impl Song {
    fn hear(&mut self, b: &Booth, deck: usize, hands: Hands, passed: f32) {
        let was = self.was;
        let new = self.take.script == Script::default();
        for (i, knob) in Knob::ALL.into_iter().enumerate() {
            let (before, now) = (was.knobs[i], hands.knobs[i]);
            if (before - now).abs() > LEAST || before != now && now == knob.rest() {
                mark(self.take.script.line(knob), self.now, if new { now } else { before }, now);
                self.was.knobs[i] = now;
            }
        }
        for (changed, step) in [(was.sync != hands.sync, Step::Match(hands.sync)), (was.lock != hands.lock, Step::Lock(hands.lock)), (was.beats != hands.beats, Step::Loop(hands.beats))] {
            if changed {
                self.step(step);
            }
        }
        self.was = Hands { knobs: self.was.knobs, ..hands };
        if let Some((to, at)) = b.hopped(deck) {
            self.take.script.steps.push((at + self.shift, Step::Jump(to)));
        }
        match (b.grabbed(deck), self.grab) {
            (Some(_), None) => self.grab = Some((self.step(Step::Scratch(vec![(0., 0.)])), 0.)),
            (Some(off), Some((at, passing))) => {
                let now = passing + passed;
                self.grab = Some((at, now));
                if let (_, Step::Scratch(moves)) = &mut self.take.script.steps[at]
                    && moves.last().is_none_or(|(t, _)| now - t >= HAND)
                {
                    moves.push((now, off));
                }
            }
            (None, _) => self.grab = None,
        }
        self.rest = match self.rest {
            _ if hands.play => None,
            None => Some(self.step(Step::Rest(0.))),
            rest => rest,
        };
        if let Some(at) = self.rest {
            self.longer(at, passed);
        }
    }
}
