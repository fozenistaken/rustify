use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use gpui::Context;

use super::dj_keys::{Act, id};
use super::shell::Shell;
use crate::effects::{self, midi::{self, Controllers}, script::Knob};
use crate::store::Prefs;

const LOOK: Duration = Duration::from_secs(1);
const PRESSED: f32 = 0.5;
const MIDDLE: f32 = 0.02;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Target {
    Act(Act),
    Fader,
    Knob(usize, Knob),
}

impl Target {
    pub(super) fn all_knobs() -> impl Iterator<Item = (Self, String)> {
        let deck = |d: usize| Knob::ALL.map(move |k| (Target::Knob(d, k), format!("{} {}", ["Left", "Right"][d], k.name().to_lowercase())));
        [(Target::Fader, "Fader".to_owned())].into_iter().chain(deck(0)).chain(deck(1))
    }

    pub(super) fn id(self) -> String {
        match self {
            Target::Act(act) => id(act),
            Target::Fader => "fader".into(),
            Target::Knob(deck, knob) => format!("{}-turn-{}", ["left", "right"][deck], knob.name()).to_lowercase(),
        }
    }
}

#[derive(Default)]
pub(super) struct Controller {
    ports: Option<Controllers>,
    looked: Option<Instant>,
    down: BTreeSet<String>,
    pub(super) asking: Option<Target>,
}

impl Controller {
    pub(super) fn here(&self) -> bool {
        self.ports.as_ref().is_some_and(Controllers::any)
    }
}

fn bind(prefs: &mut Prefs, target: Target, control: &str) {
    prefs.dj_midi.retain(|_, c| c != control);
    prefs.dj_midi.insert(target.id(), control.to_owned());
}

fn turned(knob: Knob, value: f32, span: f32) -> f32 {
    let both = value * 2. - 1.;
    let both = if both.abs() < MIDDLE { 0. } else { both };
    match knob {
        Knob::Volume => value,
        Knob::Speed => 1. + both * span,
        _ => both,
    }
}

impl Shell {
    pub(super) fn hear_controllers(&mut self, cx: &mut Context<Self>) {
        let wanted = effects::available() && (self.model.read(cx).dj.is_some() || self.desk.settings);
        if !wanted {
            (self.desk.midi.ports, self.desk.midi.asking) = (None, None);
            return;
        }
        if self.desk.midi.looked.is_none_or(|t| t.elapsed() > LOOK) {
            self.desk.midi.looked = Some(Instant::now());
            let had = self.desk.midi.here();
            self.desk.midi.ports.get_or_insert_default().look();
            if had != self.desk.midi.here() {
                cx.notify();
            }
        }
        for turn in midi::take() {
            self.hear_control(turn, cx);
        }
    }

    fn hear_control(&mut self, turn: midi::Turn, cx: &mut Context<Self>) {
        let down = turn.value >= PRESSED;
        if let Some(target) = self.desk.midi.asking {
            if down {
                self.desk.midi.asking = None;
                self.dj_pref(|p| bind(p, target, &turn.control), cx);
            }
            return;
        }
        let changed = if down { self.desk.midi.down.insert(turn.control.clone()) } else { self.desk.midi.down.remove(&turn.control) };
        let prefs = &self.model.read(cx).prefs;
        let Some(named) = prefs.dj_midi.iter().find(|(_, c)| **c == turn.control).map(|(id, _)| id.clone()) else { return };
        let span = f32::from(prefs.speed_range()) / 100.;
        if let Some((target, _)) = Target::all_knobs().find(|(t, _)| t.id() == named) {
            self.turn_booth(cx, |b| match target {
                Target::Knob(deck, Knob::Speed) => b.set_speed(deck, f64::from(turned(Knob::Speed, turn.value, span))),
                Target::Knob(deck, knob) => b.turn_knob(deck, knob, turned(knob, turn.value, span)),
                _ => b.set_fade(turn.value),
            });
        } else if let Some(act) = super::dj_keys::named(&named).filter(|_| changed) {
            match (act, down) {
                (Act::Brake, _) => self.turn_booth(cx, |b| b.set_brake(down)),
                (Act::Pad(_) | Act::Made(_), true) => self.hold_effect(act, cx),
                (Act::Pad(_) | Act::Made(_), false) => self.let_effect_go(act, cx),
                (_, true) => self.do_act(act, cx),
                (_, false) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_does_one_thing_and_the_middle_of_a_knob_is_neutral() {
        use super::super::dj_keys::Do;
        let mut p = Prefs::default();
        bind(&mut p, Target::Fader, "CC 7");
        bind(&mut p, Target::Knob(1, Knob::Bass), "CC 7");
        assert_eq!(p.dj_midi.len(), 1);
        assert_eq!(p.dj_midi["right-turn-bass"], "CC 7");
        assert_eq!([64. / 127., 1., 0.].map(|v| turned(Knob::Bass, v, 0.1)), [0., 1., -1.]);
        assert_eq!([turned(Knob::Speed, 1., 0.16), turned(Knob::Volume, 0.25, 0.16)], [1.16, 0.25]);
        let ids: BTreeSet<String> = Target::all_knobs().map(|(t, _)| t.id()).collect();
        assert_eq!(ids.len(), 13);
        assert!(ids.iter().all(|id| super::super::dj_keys::named(id).is_none()));
        assert_eq!(super::super::dj_keys::named("left-play"), Some(Act::Deck(0, Do::Play)));
    }
}
