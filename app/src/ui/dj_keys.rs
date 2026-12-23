use std::collections::BTreeMap;

use gpui::{AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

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
    Cue(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Deck(usize, Do),
    Pad(usize),
    Brake,
    Slide,
    Load,
    Fade(bool),
}

const DECK: [(Do, &str, [&str; 2]); 8 + CUES] = [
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

const TAKEN: [&str; 4] = ["escape", "tab", "f1", "backspace"];

fn all() -> impl Iterator<Item = (Act, &'static str)> {
    let decks = (0..2).flat_map(|deck| DECK.iter().map(move |(what, _, keys)| (Act::Deck(deck, *what), keys[deck])));
    decks.chain(SHARED.iter().map(|(act, _, key)| (*act, *key)))
}

fn plain(key: &str) -> String {
    if key == "\u{131}" { "i".into() } else { key.to_lowercase() }
}

fn id(act: Act) -> String {
    match act {
        Act::Deck(deck, what) => format!("{}-{what:?}", ["left", "right"][deck]).to_lowercase(),
        act => format!("{act:?}").to_lowercase(),
    }
}

pub(super) fn key_of(prefs: &Prefs, act: Act) -> String {
    prefs.dj_keys.get(&id(act)).cloned().unwrap_or_else(|| all().find(|(a, _)| *a == act).map_or("", |(_, key)| key).to_owned())
}

pub(super) fn act_of(prefs: &Prefs, key: &str) -> Option<Act> {
    let key = plain(key);
    all().map(|(act, _)| act).find(|act| key_of(prefs, *act) == key)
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
    prefs.dj_keys.retain(|id, key| standard.get(id).is_some_and(|k| k != key));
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
    fn dj_pref(&mut self, edit: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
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

    fn key_row(&self, act: Act, name: &'static str, prefs: &Prefs, cx: &mut Context<Self>) -> AnyElement {
        let asking = self.desk.asking == Some(act);
        let key = if asking { "Press a key".into() } else { key_name(&key_of(prefs, act)) };
        row(name).child(
            div()
                .id(SharedString::from(id(act)))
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
                .child(label(key, 12., FontWeight::BOLD, if asking { theme::on_accent() } else { theme::text() }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.desk.asking = (this.desk.asking != Some(act)).then_some(act);
                    cx.notify();
                })),
        )
        .into_any_element()
    }

    pub(super) fn dj_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.model.read(cx).prefs.clone();
        let beats = |all: &[u8]| all.iter().map(|b| (*b, b.to_string())).collect::<Vec<_>>();
        let slides: Vec<_> = DJ_SLIDES.iter().map(|b| (*b, format!("{b} beats"))).collect();
        let ranges: Vec<_> = DJ_RANGES.iter().map(|r| (*r, format!("{r}%"))).collect();
        let labels = [(DjLabels::Both, "Icons and names".to_owned()), (DjLabels::Icons, "Icons".into()), (DjLabels::Names, "Names".into())];
        let column = |title: &'static str| {
            div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(div().pb(px(4.)).child(label(title, 15., FontWeight::BOLD, theme::text())))
        };
        let deck = |at: usize, title: &'static str, cx: &mut Context<Self>| {
            let rows: Vec<_> = DECK.iter().map(|(what, name, _)| self.key_row(Act::Deck(at, *what), name, &p, cx)).collect();
            column(title).children(rows)
        };
        let (left, right) = (deck(0, "Left deck", cx), deck(1, "Right deck", cx));
        let shared: Vec<_> = SHARED.iter().map(|(act, name, _)| self.key_row(*act, name, &p, cx)).collect();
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
            .child(self.picks("Buttons show", p.dj_labels, &labels, |p, v| p.dj_labels = v, cx))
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
            .child(div().flex().gap(px(28.)).child(left).child(column("Both decks").children(shared)).child(right))
            .into_any_element()
    }

    pub(super) fn show_dj_settings(&mut self, on: bool, cx: &mut Context<Self>) {
        (self.desk.settings, self.desk.asking) = (on, None);
        cx.notify();
    }
}

fn row(name: &'static str) -> gpui::Div {
    div().min_h(px(34.)).flex().items_center().justify_between().gap(px(12.)).child(label(name, 13., FontWeight::NORMAL, theme::text()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_does_one_thing_and_can_be_changed() {
        let mut p = Prefs::default();
        let keys: std::collections::BTreeSet<_> = all().map(|(act, _)| key_of(&p, act)).collect();
        assert_eq!(keys.len(), all().count());
        assert!(all().all(|(act, key)| act_of(&p, key) == Some(act)));
        assert_eq!(act_of(&p, "\u{131}"), Some(Act::Deck(1, Do::Loop)), "the dotless i of a Turkish keyboard");

        assert!(bind(&mut p, Act::Deck(0, Do::Play), "W"));
        assert_eq!(act_of(&p, "w"), Some(Act::Deck(0, Do::Play)));
        assert_eq!(act_of(&p, "q"), Some(Act::Deck(0, Do::Match)), "the two keys change places");
        assert!(bind(&mut p, Act::Slide, "m") && act_of(&p, "space").is_none());
        assert!(!bind(&mut p, Act::Slide, "escape") && act_of(&p, "m") == Some(Act::Slide));
        bind(&mut p, Act::Slide, "space");
        bind(&mut p, Act::Deck(0, Do::Play), "q");
        assert!(p.dj_keys.is_empty(), "only changed keys are kept");
        assert_eq!([key_name("space"), key_name("q"), key_name(",")], ["Space", "Q", ","]);
    }
}
