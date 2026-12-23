use std::collections::BTreeMap;

use gpui::{AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

use super::dj_midi::Target;
use super::shell::Shell;
use super::zoom::px;
use super::{label, theme};
use crate::effects::{self, booth::{Booth, CUES}, dsp::Pad};
use crate::store::{DJ_LOOPS, DJ_RANGES, DJ_SLIDES, DjLabels, Prefs};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Do {
    Play,
    Match,
    Loop,
    Bass,
    Slower,
    Faster,
    Shorter,
    Longer,
    Back,
    Forward,
    Lock,
    Ahead,
    Cue(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Deck(usize, Do),
    Pad(usize),
    Made(u64),
    Brake,
    Slide,
    Load,
    Fade(bool),
}

const DECK: [(Do, &str, [&str; 2]); 12 + CUES] = [
    (Do::Play, "Play or pause", ["q", "p"]),
    (Do::Match, "Match the beat", ["w", "o"]),
    (Do::Loop, "Loop", ["e", "i"]),
    (Do::Bass, "Cut the bass", ["r", "u"]),
    (Do::Slower, "Slower", ["a", "k"]),
    (Do::Faster, "Faster", ["s", "l"]),
    (Do::Shorter, "Shorter loop", ["d", "h"]),
    (Do::Longer, "Longer loop", ["f", "j"]),
    (Do::Cue(0), "Cue 1", ["z", "v"]),
    (Do::Cue(1), "Cue 2", ["x", "b"]),
    (Do::Cue(2), "Cue 3", ["c", "n"]),
    (Do::Cue(3), "Cue 4", ["", ""]),
    (Do::Cue(4), "Cue 5", ["", ""]),
    (Do::Cue(5), "Cue 6", ["", ""]),
    (Do::Back, "Jump back", ["t", "y"]),
    (Do::Forward, "Jump ahead", ["g", ","]),
    (Do::Lock, "Keep the pitch", ["", ""]),
    (Do::Ahead, "Headphones", ["", ""]),
];

const SHARED: [(Act, &str, &str); 11] = [
    (Act::Pad(0), Pad::ALL[0].name(), "1"),
    (Act::Pad(1), Pad::ALL[1].name(), "2"),
    (Act::Pad(2), Pad::ALL[2].name(), "3"),
    (Act::Pad(3), Pad::ALL[3].name(), "4"),
    (Act::Pad(4), Pad::ALL[4].name(), "5"),
    (Act::Pad(5), Pad::ALL[5].name(), "6"),
    (Act::Brake, "Brake", "7"),
    (Act::Slide, "Slide over", "space"),
    (Act::Load, "Load the next song", "enter"),
    (Act::Fade(false), "Fader left", "left"),
    (Act::Fade(true), "Fader right", "right"),
];

const MADE: &str = "made-";
const MADE_KEYS: [&str; 6] = ["8", "9", "0", "-", "=", "\\"];
const TAKEN: [&str; 4] = ["escape", "tab", "f1", "backspace"];

fn all() -> impl Iterator<Item = (Act, &'static str)> {
    let decks = (0..2).flat_map(|deck| DECK.iter().map(move |(what, _, keys)| (Act::Deck(deck, *what), keys[deck])));
    decks.chain(SHARED.iter().map(|(act, _, key)| (*act, *key)))
}

fn plain(key: &str) -> String {
    if key == "\u{131}" { "i".into() } else { key.to_lowercase() }
}

pub(super) fn named(name: &str) -> Option<Act> {
    let made = || name.strip_prefix(MADE).and_then(|n| u64::from_str_radix(n, 16).ok()).map(Act::Made);
    all().map(|(act, _)| act).find(|act| id(*act) == name).or_else(made)
}

pub(super) fn id(act: Act) -> String {
    match act {
        Act::Deck(deck, what) => format!("{}-{what:?}", ["left", "right"][deck]).to_lowercase(),
        Act::Made(effect) => format!("{MADE}{effect:016x}"),
        act => format!("{act:?}").to_lowercase(),
    }
}

pub(super) fn key_of(prefs: &Prefs, act: Act) -> String {
    prefs.dj_keys.get(&id(act)).cloned().unwrap_or_else(|| all().find(|(a, _)| *a == act).map_or("", |(_, key)| key).to_owned())
}

pub(super) fn act_of(prefs: &Prefs, key: &str) -> Option<Act> {
    let key = plain(key);
    if key.is_empty() {
        return None;
    }
    let made = prefs.dj_keys.iter().filter(|(_, k)| **k == key).find_map(|(id, _)| u64::from_str_radix(id.strip_prefix(MADE)?, 16).ok());
    all().map(|(act, _)| act).find(|act| key_of(prefs, *act) == key).or(made.map(Act::Made))
}

pub(super) fn give_keys(prefs: &mut Prefs, effects: &[u64]) -> bool {
    let before = prefs.dj_keys.len();
    for effect in effects {
        let act = Act::Made(*effect);
        if !prefs.dj_keys.contains_key(&id(act)) {
            let free = MADE_KEYS.into_iter().find(|k| act_of(prefs, k).is_none()).unwrap_or_default();
            prefs.dj_keys.insert(id(act), free.to_owned());
        }
    }
    prefs.dj_keys.len() != before
}

fn bind(prefs: &mut Prefs, act: Act, key: &str) -> bool {
    let key = plain(key);
    if TAKEN.contains(&key.as_str()) {
        return false;
    }
    let before = key_of(prefs, act);
    if let Some(other) = act_of(prefs, &key) {
        prefs.dj_keys.insert(id(other), before);
    }
    prefs.dj_keys.insert(id(act), key);
    let standard: BTreeMap<_, _> = all().map(|(act, key)| (id(act), key)).collect();
    prefs.dj_keys.retain(|id, key| id.starts_with(MADE) || standard.get(id).is_some_and(|k| k != key));
    true
}

pub(super) fn key_name(key: &str) -> SharedString {
    let mut letters = key.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect::<String>().into(),
        None => "".into(),
    }
}

impl Shell {
    pub(super) fn dj_pref(&mut self, edit: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            edit(&mut m.prefs);
            m.prefs.save();
            let (beats, matched) = (m.prefs.loop_beats(), m.prefs.dj_match);
            effects::booth(|b: &mut Booth| b.prefer(beats, matched));
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn answer_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(act) = self.desk.asking else { return false };
        let mut done = false;
        self.dj_pref(|p| done = bind(p, act, key), cx);
        if done {
            self.desk.asking = None;
        }
        true
    }

    fn picks<T: PartialEq + Copy + 'static>(&self, name: &'static str, now: T, options: &[(T, String)], set: fn(&mut Prefs, T), cx: &mut Context<Self>) -> AnyElement {
        let pills = options.iter().cloned().enumerate().map(|(i, (value, text))| {
            let on = value == now;
            div()
                .id((name, i))
                .px(px(12.))
                .py(px(5.))
                .rounded_full()
                .bg(if on { theme::accent() } else { theme::selected() })
                .when(!on, |d| d.hover(|s| s.bg(theme::track())))
                .cursor_pointer()
                .child(label(text, 12., FontWeight::BOLD, if on { theme::on_accent() } else { theme::text() }))
                .on_click(cx.listener(move |this, _, _, cx| this.dj_pref(|p| set(p, value), cx)))
        });
        row(name).child(div().flex().gap(px(6.)).children(pills)).into_any_element()
    }

    fn flips(&self, name: &'static str, on: bool, flip: fn(&mut Prefs), cx: &mut Context<Self>) -> AnyElement {
        row(name).child(super::switch(name, on).on_click(cx.listener(move |this, _, _, cx| this.dj_pref(flip, cx)))).into_any_element()
    }

    fn midi_cap(&self, target: Target, prefs: &Prefs, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.desk.midi.here() {
            return None;
        }
        let asking = self.desk.midi.asking == Some(target);
        let set = prefs.dj_midi.get(&target.id()).cloned();
        let text = if asking { "Turn or press it".to_owned() } else { set.clone().unwrap_or_else(|| "+".into()) };
        let id = target.id();
        Some(
            key_box(format!("midi-{id}"), text, asking)
                .tooltip(super::tip("The knob or button on your controller. Right-click clears it"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.desk.midi.asking = (this.desk.midi.asking != Some(target)).then_some(target);
                    cx.notify();
                }))
                .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.dj_pref(|p| _ = p.dj_midi.remove(&id), cx);
                }))
                .into_any_element(),
        )
    }

    fn key_row(&self, act: Act, name: impl Into<SharedString>, prefs: &Prefs, cx: &mut Context<Self>) -> AnyElement {
        let asking = self.desk.asking == Some(act);
        let key = if asking { "Press a key".into() } else { key_name(&key_of(prefs, act)) };
        let key = key_box(id(act), key, asking).on_click(cx.listener(move |this, _, _, cx| {
            this.desk.asking = (this.desk.asking != Some(act)).then_some(act);
            cx.notify();
        }));
        let midi = self.midi_cap(Target::Act(act), prefs, cx);
        row(name).child(div().flex_none().flex().gap(px(6.)).children(midi).child(key)).into_any_element()
    }

    pub(super) fn dj_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.model.read(cx).prefs.clone();
        let beats = |all: &[u8]| all.iter().map(|b| (*b, b.to_string())).collect::<Vec<_>>();
        let slides: Vec<_> = DJ_SLIDES.iter().map(|b| (*b, format!("{b} beats"))).collect();
        let ranges: Vec<_> = DJ_RANGES.iter().map(|r| (*r, format!("{r}%"))).collect();
        let labels = [(DjLabels::Names, "Names".to_owned()), (DjLabels::Icons, "Icons".into())];
        let column = |title: &'static str| {
            div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(div().pb(px(4.)).child(label(title, 15., FontWeight::BOLD, theme::text())))
        };
        let deck = |at: usize, title: &'static str, cx: &mut Context<Self>| {
            let rows: Vec<_> = DECK.iter().map(|(what, name, _)| self.key_row(Act::Deck(at, *what), *name, &p, cx)).collect();
            column(title).children(rows)
        };
        let (left, right) = (deck(0, "Left deck", cx), deck(1, "Right deck", cx));
        let made: Vec<(Act, String)> = self.model.read(cx).made.iter().map(|e| (Act::Made(e.id), e.name().to_owned())).collect();
        let mut shared: Vec<_> = SHARED.iter().map(|(act, name, _)| self.key_row(*act, *name, &p, cx)).collect();
        shared.extend(made.into_iter().map(|(act, name)| self.key_row(act, name, &p, cx)));
        let turns: Vec<_> = Target::all_knobs().filter_map(|(target, name)| Some(row(name).w(gpui::relative(0.3)).child(self.midi_cap(target, &p, cx)?))).collect();
        let phones = self.phones_row(&p, cx);
        let changed = !p.dj_keys.is_empty();
        div()
            .id("dj-settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div().flex().items_center().justify_between().child(label("Deck settings", 24., FontWeight::BOLD, theme::text())).child(
                    super::setup::button("dj-settings-done", "Done", true).on_click(cx.listener(|this, _, _, cx| this.show_dj_settings(false, cx))),
                ),
            )
            .child(self.picks("Deck buttons show", p.dj_labels, &labels, |p, v| p.dj_labels = v, cx))
            .child(self.picks("Middle buttons show", p.dj_middle, &labels, |p, v| p.dj_middle = v, cx))
            .child(self.flips("More tools: cues 4 to 6, jumps, high, mid, low", p.dj_more, |p| p.dj_more = !p.dj_more, cx))
            .child(phones)
            .child(self.flips("Keys on the buttons", !p.dj_hide_keys, |p| p.dj_hide_keys = !p.dj_hide_keys, cx))
            .child(self.flips("Match the beat of every new song", p.dj_match, |p| p.dj_match = !p.dj_match, cx))
            .child(self.picks("Slide over takes", p.slide_beats(), &slides, |p, v| p.dj_slide = v, cx))
            .child(self.picks("Beats in a new loop", p.loop_beats(), &beats(&DJ_LOOPS), |p, v| p.dj_loop = v, cx))
            .child(self.picks("Speed goes up and down by", p.speed_range(), &ranges, |p, v| p.dj_range = v, cx))
            .child(
                div()
                    .pt(px(14.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(54.))
                    .child(label("Keys", 20., FontWeight::BOLD, theme::text()))
                    .when(changed, |d| d.child(super::setup::button("dj-keys-reset", "Reset keys", false).on_click(cx.listener(|this, _, _, cx| this.dj_pref(|p| p.dj_keys.clear(), cx))))),
            )
            .child(if turns.is_empty() {
                label("Plug in a MIDI controller to give its knobs and buttons a job here", 13., FontWeight::NORMAL, theme::text_2()).into_any_element()
            } else {
                div().flex().flex_wrap().gap_x(px(28.)).children(turns).into_any_element()
            })
            .child(div().flex().gap(px(28.)).child(left).child(column("Both decks").children(shared)).child(right))
            .into_any_element()
    }

    fn phones_row(&self, p: &Prefs, cx: &mut Context<Self>) -> AnyElement {
        let none = (None, "Off".to_owned());
        let devices = self.desk.outputs.iter().map(|(id, name)| (Some(id.clone()), name.clone()));
        let picks: Vec<_> = [none].into_iter().chain(devices).enumerate().map(|(i, (device, name))| {
            let on = p.dj_phones == device;
            key_box(format!("phones-{i}"), name, on).rounded_full().on_click(cx.listener(move |this, _, _, cx| {
                let device = device.clone();
                effects::set_phones(device.clone());
                this.dj_pref(|p| p.dj_phones = device, cx);
            }))
        }).collect();
        row("Headphones play on").child(div().flex().flex_wrap().justify_end().gap(px(6.)).children(picks)).into_any_element()
    }

    pub(super) fn show_dj_settings(&mut self, on: bool, cx: &mut Context<Self>) {
        (self.desk.settings, self.desk.asking, self.desk.midi.asking) = (on, None, None);
        if on {
            self.desk.outputs = effects::outputs();
        }
        cx.notify();
    }
}

fn key_box(id: String, text: impl Into<SharedString>, asking: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .h(px(26.))
        .min_w(px(30.))
        .px(px(9.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .cursor_pointer()
        .bg(if asking { theme::accent() } else { theme::selected() })
        .when(!asking, |d| d.hover(|s| s.bg(theme::track())))
        .child(label(text, 12., FontWeight::BOLD, if asking { theme::on_accent() } else { theme::text() }))
}

fn row(name: impl Into<SharedString>) -> gpui::Div {
    div().min_h(px(34.)).flex().items_center().justify_between().gap(px(12.)).child(label(name, 13., FontWeight::NORMAL, theme::text()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_does_one_thing_and_can_be_changed() {
        let mut p = Prefs::default();
        let bound = || all().filter(|(_, key)| !key.is_empty());
        let keys: std::collections::BTreeSet<_> = bound().map(|(act, _)| key_of(&p, act)).collect();
        assert_eq!(keys.len(), bound().count());
        assert!(bound().all(|(act, key)| act_of(&p, key) == Some(act)));
        assert_eq!(act_of(&p, ""), None);
        assert_eq!(act_of(&p, "\u{131}"), Some(Act::Deck(1, Do::Loop)), "the dotless i of a Turkish keyboard");

        assert!(bind(&mut p, Act::Deck(0, Do::Play), "W"));
        assert_eq!(act_of(&p, "w"), Some(Act::Deck(0, Do::Play)));
        assert_eq!(act_of(&p, "q"), Some(Act::Deck(0, Do::Match)), "the two keys change places");
        assert!(bind(&mut p, Act::Slide, "m") && act_of(&p, "space").is_none());
        assert!(!bind(&mut p, Act::Slide, "escape") && act_of(&p, "m") == Some(Act::Slide));
        bind(&mut p, Act::Slide, "space");
        bind(&mut p, Act::Deck(0, Do::Play), "q");
        assert!(p.dj_keys.is_empty(), "only changed keys are kept");
        assert!(give_keys(&mut p, &[7, 9]) && !give_keys(&mut p, &[7, 9]));
        assert_eq!([act_of(&p, "8"), act_of(&p, "9")], [Some(Act::Made(7)), Some(Act::Made(9))]);
        assert!(bind(&mut p, Act::Made(9), "1"));
        assert_eq!([act_of(&p, "1"), act_of(&p, "9")], [Some(Act::Made(9)), Some(Act::Pad(0))], "it changes places with Underwater");
        assert_eq!([key_name("space"), key_name("q"), key_name(",")], ["Space", "Q", ","]);
    }
}
