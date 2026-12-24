use std::cell::{Cell, RefCell};
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, ContentMask, Context, Focusable, FontWeight, IntoElement, MouseButton, ParentElement, Pixels, Point, Rgba, SharedString, Styled, Window, canvas, div,
    fill, point, prelude::*, relative, size,
};

use super::dj_crate::SongDrag;
use super::dj_keys::{Act, Do, act_of, key_name, key_of};
use super::dj_scene::{self, Camera, Cover, Disc, Look, Part, Pose, TURN_SECONDS};
use super::effects::{filter_at, slide, two_way};
use super::player_bar::{follow_mouse, fraction, measure};
use super::shell::Shell;
use super::zoom::{self, px, unpx};
use super::{icon, label, theme};
use crate::effects::{self, booth::{BEFORE, BLOCK_SECONDS, Booth, CUES, DeckView, HOP_BEATS, View}, dsp::Pad, script::Knob};
use crate::nav::Route;
use crate::queue::Held;
use crate::store::DjLabels;

const WAVES_H: f32 = 92.;
const INFO_W: (f32, f32) = (170., 210.);
const BUTTON_H: f32 = 36.;
const LOW_H: f32 = 30.;
const NEEDLE: f32 = 0.3;
const SHOWN: f32 = 176.;
const PADS_W: f32 = 280.;
const TIGHT_PADS_W: f32 = 232.;
const TIGHT: f32 = 1000.;
const ROOMY: f32 = 1240.;
const CLOSE: f32 = 520.;
const LARGE: (f32, f32) = (1400., 900.);
const LARGEST: f32 = 1.45;
const KNOB_TRAVEL: f32 = 160.;
const GAP: f32 = 6.;
const NOTCH: f64 = 0.005;
const NUDGE: f32 = 0.1;
const AHEAD: f32 = 5.;
const TONES: [(Knob, &str); 3] = [(Knob::High, "High"), (Knob::Mid, "Mid"), (Knob::Bass, "Low")];
const CUES_SHOWN: usize = 3;
const FRAME: Duration = Duration::from_millis(13);
const STACKED: f32 = 820.;
const STAGE_H: f32 = 130.;
const SHORT: f32 = 720.;
const REPEAT: Duration = Duration::from_millis(260);
const CLICK: Duration = Duration::from_millis(220);
const FADER_PER_SECOND: f32 = 0.9;
const SPEED_PER_SECOND: f64 = 0.06;

#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Record { deck: usize, angle: f32, turned: f32, since: Instant },
    Fader,
    Speed(usize),
    Tone(usize, Knob),
    Wave { deck: usize, from: f32, speed: f32 },
    Pitch(usize),
    Knob { deck: usize, from: f32, was: f32 },
}

#[derive(Default)]
pub(super) struct Desk {
    scene: Rc<Cell<Bounds<Pixels>>>,
    strips: Rc<Cell<Bounds<Pixels>>>,
    discs: Rc<RefCell<[Disc; 2]>>,
    set: Rc<RefCell<dj_scene::Set>>,
    sliders: [[Rc<Cell<Bounds<Pixels>>>; 6]; 2],
    hold: Option<Hold>,
    keys: Vec<(String, Instant)>,
    arm: [f32; 2],
    leads: [f32; 2],
    queued: bool,
    tight: bool,
    close: bool,
    short: bool,
    button_h: f32,
    larger: f32,
    drawn: Option<Instant>,
    folded: bool,
    side_was: bool,
    pub(super) settings: bool,
    pub(super) asking: Option<Act>,
    pub(super) midi: super::dj_midi::Controller,
    pub(super) outputs: Vec<(String, String)>,
}

fn next_frame(shell: gpui::WeakEntity<Shell>, last: Instant, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        if last.elapsed() < FRAME {
            next_frame(shell, last, window);
        } else {
            let _ = shell.update(cx, |shell, cx| {
                shell.desk.queued = false;
                cx.notify();
            });
        }
    });
}

fn heard(fade: f32) -> [f32; 2] {
    [(2. - 2. * fade).min(1.), (2. * fade).min(1.)]
}

fn cap(name: SharedString, lit: bool, down: bool) -> gpui::Div {
    let (face, ink) = match (lit, down) {
        (true, false) => (0x0000002e, theme::on_accent()),
        (true, true) => (0x00000057, theme::on_accent()),
        (false, false) => (0xffffff1f, theme::text_2()),
        (false, true) => (0xffffff4d, theme::text()),
    };
    div()
        .flex_none()
        .line_height(relative(1.2))
        .h(px(18.))
        .min_w(px(18.))
        .px(px(5.))
        .pb(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .bg(gpui::rgba(face))
        .child(label(name, 10., FontWeight::BOLD, ink))
}

fn turn_between(from: f32, to: f32) -> f32 {
    let d = from - to;
    (d + PI).rem_euclid(TAU) - PI
}

fn wave_seconds(across: f32, speed: f32) -> f64 {
    f64::from(across * SHOWN * speed) * BLOCK_SECONDS
}

fn speed_name(speed: f32) -> String {
    let percent = (speed - 1.) * 100.;
    if percent.abs() < 0.05 { "0%".into() } else { format!("{percent:+.1}%") }
}

impl Shell {
    pub(super) fn at_booth(&self, cx: &Context<Self>) -> bool {
        *self.model.read(cx).history.current() == Route::Dj && self.model.read(cx).dj.is_some()
    }

    pub(super) fn focus_crate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.side_open = true;
            cx.notify();
        });
        window.focus(&self.side.read(cx).records.search.read(cx).focus_handle(cx), cx);
    }

    pub(super) fn deck_act(&self, key: &str, cx: &Context<Self>) -> Option<Act> {
        self.at_booth(cx).then(|| act_of(&self.model.read(cx).prefs, key)).flatten()
    }

    fn speed_span(&self, cx: &Context<Self>) -> f32 {
        f32::from(self.model.read(cx).prefs.speed_range()) / 100.
    }

    pub(super) fn booth_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let mut since = Instant::now();
        match self.deck_act(key, cx) {
            Some(Act::Fade(_)) => since -= REPEAT,
            Some(Act::Pad(_) | Act::Made(_)) | None => return false,
            Some(act) => self.do_act(act, cx),
        }
        self.desk.keys.push((key.to_owned(), since));
        cx.notify();
        true
    }

    pub(super) fn do_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::Deck(deck, what) => self.press_deck(deck, what, cx),
            Act::Brake => self.turn_booth(cx, |b| b.set_brake(true)),
            Act::Slide => self.slide_fader(cx),
            Act::Load => self.model.update(cx, |m, cx| {
                m.load_next();
                cx.notify();
            }),
            Act::Fade(right) => self.turn_booth(cx, |b| {
                let fade = b.view().fade;
                b.set_fade(fade + if right { NUDGE } else { -NUDGE });
            }),
            Act::Pad(_) | Act::Made(_) => {}
        }
    }

    fn press_deck(&mut self, deck: usize, what: Do, cx: &mut Context<Self>) {
        match what {
            Do::Play => self.toggle_deck(deck, cx),
            Do::Match => self.turn_booth(cx, |b| b.toggle_sync(deck)),
            Do::Loop => self.turn_booth(cx, |b| b.toggle_loop(deck)),
            Do::Bass => self.turn_booth(cx, |b| b.toggle_bass(deck)),
            Do::Slower => self.nudge_speed(deck, -NOTCH, cx),
            Do::Faster => self.nudge_speed(deck, NOTCH, cx),
            Do::Shorter | Do::Longer => self.turn_booth(cx, |b| b.resize_loop(deck, what == Do::Longer)),
            Do::Back | Do::Forward => self.turn_booth(cx, |b| b.jump(deck, if what == Do::Back { -HOP_BEATS } else { HOP_BEATS })),
            Do::Lock => self.turn_booth(cx, |b| b.toggle_lock(deck)),
            Do::Ahead => {
                if self.model.read(cx).prefs.dj_phones.is_none() {
                    self.model.update(cx, |m, cx| m.show_notice("Choose your headphones in Deck settings first".into(), cx));
                    return;
                }
                effects::booth(|b| b.toggle_ahead(deck));
                cx.notify();
            }
            Do::Cue(cue) => self.turn_booth(cx, |b| b.press_cue(deck, cue)),
        }
    }

    pub(super) fn clear_cue_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(Act::Deck(deck, Do::Cue(cue))) = self.deck_act(key, cx) else { return false };
        self.turn_booth(cx, |b| b.clear_cue(deck, cue));
        true
    }

    pub(super) fn booth_key_up(&mut self, key: &str, cx: &mut Context<Self>) {
        let before = self.desk.keys.len();
        self.desk.keys.retain(|(k, _)| k != key);
        if self.deck_act(key, cx) == Some(Act::Brake) && self.desk.keys.len() < before {
            self.turn_booth(cx, |b| b.set_brake(false));
        }
    }

    pub(super) fn release_booth(&mut self, cx: &mut Context<Self>) {
        self.desk.keys.clear();
        self.let_go(cx);
        effects::booth(|b| b.set_brake(false));
    }

    pub(super) fn slide_fader(&mut self, cx: &mut Context<Self>) {
        let beats = self.model.read(cx).prefs.slide_beats();
        self.turn_booth(cx, |b| b.slide(beats));
    }

    pub(super) fn turn_booth(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Booth)) {
        self.model.update(cx, |m, _| m.touch_decks());
        effects::booth(f);
        cx.notify();
    }

    fn toggle_deck(&self, deck: usize, cx: &mut Context<Self>) {
        self.turn_booth(cx, |b| {
            let playing = b.view().decks[deck].playing;
            b.set_play(deck, !playing);
        });
        self.model.update(cx, |_, cx| cx.notify());
    }

    fn nudge_speed(&self, deck: usize, by: f64, cx: &mut Context<Self>) {
        self.turn_booth(cx, |b| {
            let speed = f64::from(b.view().decks[deck].speed) + by;
            b.set_speed(deck, if (speed - 1.).abs() < NOTCH / 4. { 1. } else { speed });
        });
    }

    fn slide_speed(&self, deck: usize, v: f32, cx: &mut Context<Self>) {
        let notched = (f64::from(v * self.speed_span(cx)) / NOTCH).round() * NOTCH;
        self.turn_booth(cx, |b| b.set_speed(deck, 1. + notched));
    }

    fn held_keys(&mut self, passed: f32, view: &View, cx: &mut Context<Self>) {
        for (key, since) in self.desk.keys.clone() {
            if since.elapsed() < REPEAT {
                continue;
            }
            let step = f64::from(passed) * SPEED_PER_SECOND;
            match self.deck_act(&key, cx) {
                Some(Act::Fade(right)) => self.turn_booth(cx, |b| b.set_fade(view.fade + passed * if right { FADER_PER_SECOND } else { -FADER_PER_SECOND })),
                Some(Act::Deck(deck, Do::Slower)) => self.nudge_speed(deck, -step, cx),
                Some(Act::Deck(deck, Do::Faster)) => self.nudge_speed(deck, step, cx),
                _ => {}
            }
        }
    }

    fn take_hold(&mut self, e: &gpui::MouseDownEvent, cx: &mut Context<Self>) {
        let camera = Camera::fit(self.desk.scene.get());
        let again = e.click_count == 2;
        match camera.part(e.position) {
            Some(Part::Record(deck, angle)) => {
                self.desk.hold = Some(Hold::Record { deck, angle, turned: 0., since: Instant::now() });
                self.turn_booth(cx, |b| b.scratch(deck, Some(0.)));
            }
            Some(Part::Fader) => {
                self.desk.hold = Some(Hold::Fader);
                self.pull(e.position, cx);
            }
            Some(Part::Start(deck)) => self.toggle_deck(deck, cx),
            Some(Part::Pitch(deck)) if again => self.turn_booth(cx, |b| b.set_speed(deck, 1.)),
            Some(Part::Pitch(deck)) => {
                self.desk.hold = Some(Hold::Pitch(deck));
                self.pull(e.position, cx);
            }
            Some(Part::Knob(deck)) if again => self.turn_booth(cx, |b| b.set_filter(deck, 0.)),
            Some(Part::Knob(deck)) => {
                let was = super::dj::view().map_or(0., |v| v.decks[deck].filter);
                self.desk.hold = Some(Hold::Knob { deck, from: unpx(e.position.y), was });
            }
            None => {}
        }
    }

    fn grab_wave(&mut self, deck: usize, e: &gpui::MouseDownEvent, cx: &mut Context<Self>) {
        let speed = super::dj::view().map_or(1., |v| v.decks[deck].speed);
        self.desk.hold = Some(Hold::Wave { deck, from: unpx(e.position.x), speed });
        self.turn_booth(cx, |b| b.scratch(deck, Some(0.)));
    }

    fn pull(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let camera = Camera::fit(self.desk.scene.get());
        match self.desk.hold {
            Some(Hold::Record { deck, angle, turned, since }) => {
                let now = camera.angle(deck, at);
                let turned = turned + turn_between(angle, now);
                self.desk.hold = Some(Hold::Record { deck, angle: now, turned, since });
                self.turn_booth(cx, |b| b.scratch(deck, Some(f64::from(turned / TAU * TURN_SECONDS))));
            }
            Some(Hold::Fader) => self.turn_booth(cx, |b| b.set_fade(camera.fader(at).0)),
            Some(Hold::Speed(deck)) => {
                let v = fraction(self.desk.sliders[deck][0].get(), at) * 2. - 1.;
                self.slide_speed(deck, v, cx);
            }
            Some(Hold::Pitch(deck)) => self.slide_speed(deck, camera.pitch(deck, at), cx),
            Some(Hold::Knob { deck, from, was }) => {
                let v = filter_at((was + 1.) / 2. + (from - unpx(at.y)) / KNOB_TRAVEL);
                self.turn_booth(cx, |b| b.set_filter(deck, v.clamp(-1., 1.)));
            }
            Some(Hold::Wave { deck, from, speed }) => {
                let across = (from - unpx(at.x)) / unpx(self.desk.strips.get().size.width).max(1.);
                self.turn_booth(cx, |b| b.scratch(deck, Some(wave_seconds(across, speed))));
            }
            Some(Hold::Tone(deck, knob)) => {
                let at = fraction(self.desk.sliders[deck][slider_of(knob)].get(), at);
                let v = if knob == Knob::Volume { at } else { filter_at(at) };
                self.turn_booth(cx, |b| b.turn_knob(deck, knob, v));
            }
            None => {}
        }
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        match self.desk.hold.take() {
            Some(Hold::Record { deck, turned, since, .. }) => {
                self.turn_booth(cx, |b| b.scratch(deck, None));
                if turned.abs() < 0.03 && since.elapsed() < CLICK {
                    self.toggle_deck(deck, cx);
                }
            }
            Some(Hold::Wave { deck, .. }) => self.turn_booth(cx, |b| b.scratch(deck, None)),
            _ => {}
        }
    }

    fn roll(&mut self, e: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        let camera = Camera::fit(self.desk.scene.get());
        let up = unpx(e.delta.pixel_delta(px(20.)).y).signum();
        match camera.part(e.position) {
            Some(Part::Record(deck, _) | Part::Pitch(deck)) => self.nudge_speed(deck, f64::from(up) * NOTCH, cx),
            Some(Part::Knob(deck)) => self.turn_booth(cx, |b| {
                let turn = b.view().decks[deck].filter + up * 0.1;
                b.set_filter(deck, if turn.abs() < 0.05 { 0. } else { turn.clamp(-1., 1.) });
            }),
            _ => self.turn_booth(cx, |b| {
                let fade = b.view().fade;
                b.set_fade(fade + up * 0.04);
            }),
        }
    }

    fn drop_song(&mut self, song: Held, deck: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.search_open = false;
        self.search.update(cx, |s, cx| s.set_text("", cx));
        self.model.update(cx, |m, cx| {
            m.load_song(song, Some(deck));
            cx.notify();
        });
    }

    fn takes_songs(&self, el: gpui::Stateful<gpui::Div>, deck: usize, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        el.rounded(px(12.))
            .drag_over::<SongDrag>(|s, _, _, _| s.bg(gpui::rgba(0xffffff14)))
            .on_drop(cx.listener(move |this, d: &SongDrag, window, cx| this.drop_song(d.song.clone(), deck, window, cx)))
    }

    fn enter_booth(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.desk.folded = std::mem::take(&mut self.lib_open);
        let roomy = unpx(window.viewport_size().width) >= ROOMY;
        self.desk.side_was = self.model.update(cx, |m, _| std::mem::replace(&mut m.side_open, roomy));
    }

    pub(super) fn leave_booth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.drawn.take().is_some() {
            self.desk.discs.borrow_mut().iter_mut().for_each(|d| d.release(window));
            self.desk.set.take();
            let was = self.desk.side_was;
            self.model.update(cx, |m, _| m.side_open = was);
        }
        if std::mem::take(&mut self.desk.folded) {
            self.lib_open = true;
        }
    }

    fn dress(&mut self, passed: f32, cx: &mut Context<Self>) {
        let songs = self.model.read(cx).dj.as_ref().map(|d| d.songs.clone()).unwrap_or_default();
        for (deck, song) in songs.iter().enumerate() {
            let url = song.as_ref().and_then(|s| s.cover.clone());
            let mut discs = self.desk.discs.borrow_mut();
            let disc = &mut discs[deck];
            if disc.uri != url {
                match (&url, self.model.update(cx, |m, _| m.cover(url.as_deref()))) {
                    (None, _) => disc.dress(None),
                    (Some(_), Some(image)) => disc.dress(Cover::new(&image.bytes)),
                    (Some(_), None) => continue,
                }
                disc.uri = url;
            }
            if disc.uri.is_some() {
                disc.shown = (disc.shown + passed * 5.).min(1.);
            }
        }
    }

    pub(super) fn dj_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.desk.settings && self.desk.drawn.is_none() {
            return div().size_full().p(px(20.)).flex().flex_col().child(self.dj_settings(cx)).into_any_element();
        }
        let Some(view) = super::dj::view().filter(|_| self.model.read(cx).dj.is_some()) else {
            return self.closed_booth(cx);
        };
        if self.desk.drawn.is_none() {
            self.enter_booth(window, cx);
        }
        let passed = self.desk.drawn.replace(Instant::now()).map_or(0., |t| t.elapsed().as_secs_f32().min(0.1));
        self.held_keys(passed, &view, cx);
        self.dress(passed, cx);
        for (arm, deck) in self.desk.arm.iter_mut().zip(&view.decks) {
            let on = if deck.playing && deck.loaded { 1. } else { 0. };
            *arm = if (on - *arm).abs() < 0.001 { on } else { *arm + (on - *arm) * (1. - (-passed / 0.12).exp()) };
        }
        if self.booth_moves(&view) && !std::mem::replace(&mut self.desk.queued, true) {
            next_frame(cx.entity().downgrade(), Instant::now(), window);
        }
        let wide = unpx(self.desk.scene.get().size.width);
        self.desk.tight = wide < TIGHT;
        let high = unpx(window.viewport_size().height);
        self.desk.larger = (wide / LARGE.0).min(high / LARGE.1).clamp(1., LARGEST);
        let stacked = wide > 0. && wide < STACKED;
        let beside = if stacked { 24. } else if self.desk.tight { TIGHT_PADS_W + 40. } else { PADS_W + 56. };
        self.desk.close = (wide / self.desk.larger - beside) / 2. < CLOSE;
        self.desk.short = high < SHORT;
        let prefs = &self.model.read(cx).prefs;
        let two_lines = self.desk.close && [prefs.dj_labels, prefs.dj_middle].contains(&DjLabels::Names);
        self.desk.button_h = match (two_lines, self.desk.short) {
            (true, true) => 42.,
            (true, false) => 50.,
            (false, true) => LOW_H,
            (false, false) => BUTTON_H,
        };
        let ([left, right], pads) = zoom::larger(self.desk.larger, || {
            ([0, 1].map(|deck| self.deck_controls(deck, &view, cx).into_any_element()), self.booth_pads(&view, stacked, cx))
        });
        let controls = if stacked {
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(div().flex().gap(px(24.)).child(left).child(right))
                .child(pads)
        } else {
            div().flex_none().flex().gap(px(if self.desk.tight { 20. } else { 28. })).child(left).child(pads).child(right)
        };
        div()
            .id("dj-page")
            .size_full()
            .overflow_y_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .line_height(relative(1.25))
            .child(follow_mouse(cx, |this: &mut Self, at, released, cx| {
                if this.desk.hold.is_some() {
                    if released { this.let_go(cx) } else { this.pull(at, cx) }
                }
            }))
            .map(|d| if self.desk.settings { d.child(self.dj_settings(cx)) } else {
                let named = (!self.desk.short).then(|| zoom::larger(self.desk.larger, || self.stage_buttons(cx).into_any_element()));
                d.child(zoom::larger(self.desk.larger, || self.waves(&view, cx).into_any_element())).children(named).child(self.stage(&view, cx))
            })
            .child(controls)
            .into_any_element()
    }

    fn booth_moves(&mut self, view: &View) -> bool {
        let leads = view.decks.each_ref().map(|d| d.lead);
        let filling = std::mem::replace(&mut self.desk.leads, leads) != leads;
        let desk = &self.desk;
        filling
            || desk.hold.is_some()
            || !desk.keys.is_empty()
            || view.sliding
            || view.decks.iter().any(|d| d.playing || d.loading || d.rate != 0. || d.level > 0.001)
            || desk.arm.iter().any(|a| *a > 0.001)
            || desk.discs.borrow().iter().any(|d| d.uri.is_some() && d.shown < 1.)
    }

    fn closed_booth(&self, cx: &mut Context<Self>) -> AnyElement {
        let ready = self.model.read(cx).dj_ready();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(super::setup::button("dj-open", if ready { "Start mixing" } else { "Play on this computer to mix" }, ready).on_click(cx.listener(
                |this, _, _, cx| {
                    this.model.update(cx, |m, cx| {
                        m.open_dj();
                        cx.notify();
                    })
                },
            )))
            .into_any_element()
    }

    fn how_much_is_loaded(&self, deck: usize, view: &DeckView, cx: &mut Context<Self>) -> Option<String> {
        let part = self.model.read(cx).dj.as_ref().map_or(0., |d| d.loaded[deck]);
        match (view.playing, view.whole) {
            (false, true) => Some("Loaded".into()),
            (playing, false) if part > 0. && (!playing || view.lead > AHEAD) => Some(format!("{:.0}% loaded", part * 100.)),
            _ => None,
        }
    }

    fn song_info(&self, deck: usize, view: &DeckView, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let song = self.model.read(cx).dj.as_ref().and_then(|d| d.songs[deck].clone());
        let right = deck == 1;
        let (name, artists) = match song {
            Some(s) => (s.name, s.artists),
            None if view.loading => ("Loading".into(), String::new()),
            None => ("Drop a song here".into(), String::new()),
        };
        let loaded = self.how_much_is_loaded(deck, view, cx).map(|t| label(t, 11., FontWeight::SEMIBOLD, theme::text_3()));
        let name_size = if name.chars().count() > 26 { 13. } else { 16. };
        self.takes_songs(div().id(("dj-info", deck)), deck, cx)
            .w(px(if self.desk.tight { INFO_W.0 } else { INFO_W.1 }))
            .h(px(WAVES_H))
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .when(right, |d| d.items_end().text_right())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .when(right, |d| d.items_end())
                    .child(label(name, name_size, FontWeight::BOLD, theme::text()))
                    .child(label(artists, 12., FontWeight::NORMAL, theme::text_2())),
            )
            .children(match view.bpm {
                Some(bpm) => Some(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(5.))
                        .child(label(format!("{bpm:.1}"), 24., FontWeight::BOLD, theme::text()))
                        .child(label("BPM", 11., FontWeight::SEMIBOLD, theme::text_3()))
                        .children(loaded.map(|l| l.ml(px(8.)))),
                ),
                None => view.loaded.then(|| label("Finding the beat", 12., FontWeight::SEMIBOLD, theme::text_3())),
            })
    }

    fn waves(&self, view: &View, cx: &mut Context<Self>) -> impl IntoElement {
        let (decks, loud) = (view.decks, heard(view.fade));
        let late = view.at.elapsed().as_secs_f64().min(0.05);
        let gap = px(GAP);
        let strips = canvas(|_, _, _| (), move |b, _, window, _| {
            let tall = (b.size.height - gap) / 2.;
            for (deck, d) in decks.iter().enumerate() {
                let strip = Bounds::new(point(b.origin.x, b.origin.y + (tall + gap) * deck as f32), size(b.size.width, tall));
                window.paint_quad(fill(strip, theme::card()).corner_radii(px(10.)));
                wave_strip(strip, d, late, loud[deck], window);
            }
            let x = b.origin.x + b.size.width * NEEDLE;
            window.paint_quad(fill(Bounds::new(point(x - px(1.), b.origin.y), size(px(2.), b.size.height)), theme::text()));
        })
        .size_full();
        let grips = [0, 1].map(|deck| {
            self.takes_songs(div().id(("dj-wave", deck)), deck, cx)
                .flex_1()
                .cursor_ew_resize()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.grab_wave(deck, e, cx)))
        });
        let strips = div()
            .relative()
            .flex_1()
            .h(px(WAVES_H))
            .child(measure(&self.desk.strips))
            .child(strips)
            .child(div().absolute().inset_0().flex().flex_col().gap(px(GAP)).children(grips));
        div()
            .flex_none()
            .flex()
            .gap(px(20.))
            .child(self.song_info(0, &view.decks[0], cx))
            .child(strips)
            .child(self.song_info(1, &view.decks[1], cx))
    }

    fn stage(&self, view: &View, cx: &mut Context<Self>) -> impl IntoElement {
        let late = view.at.elapsed().as_secs_f32().min(0.05);
        let (discs, set) = (self.desk.discs.clone(), self.desk.set.clone());
        let span = self.speed_span(cx);
        let look = Look {
            turned: view.decks.each_ref().map(|d| ((d.seconds / f64::from(TURN_SECONDS)).fract()) as f32 + d.rate * late / TURN_SECONDS),
            heard: std::array::from_fn(|i| if view.decks[i].playing { heard(view.fade)[i] } else { 0. }),
            level: view.decks.each_ref().map(|d| d.level),
            pose: Pose {
                arm: self.desk.arm,
                playing: view.decks.each_ref().map(|d| d.playing),
                speed: view.decks.each_ref().map(|d| ((d.speed - 1.) / span).clamp(-1., 1.)),
                filter: view.decks.each_ref().map(|d| d.filter),
                fade: view.fade,
            },
        };
        let lands = |deck: usize, cx: &mut Context<Self>| {
            self.takes_songs(div().id(("dj-land", deck)), deck, cx).flex_1().h_full()
        };
        div()
            .id("dj-stage")
            .relative()
            .flex_1()
            .min_h(px(STAGE_H))
            .w_full()
            .child(measure(&self.desk.scene))
            .child(canvas(|_, _, _| (), move |b, _, window, _| dj_scene::paint(b, &look, &mut discs.borrow_mut(), &mut set.borrow_mut(), window)).absolute().inset_0())
            .child(div().absolute().inset_0().flex().child(lands(0, cx)).child(lands(1, cx)))
            .cursor_grab()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| this.take_hold(e, cx)))
            .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, _, cx| this.roll(e, cx)))
            .children(self.desk.short.then(|| self.stage_buttons(cx)))
    }

    fn key_cap(&self, act: Act, lit: bool, cx: &Context<Self>) -> Option<gpui::Div> {
        let p = &self.model.read(cx).prefs;
        let down = self.desk.keys.iter().any(|(k, _)| act_of(p, k) == Some(act));
        let key = key_of(p, act);
        (!p.hide_shortcuts && !p.dj_hide_keys && !key.is_empty()).then(|| cap(key_name(&key), lit, down))
    }

    fn control(&self, id: impl Into<gpui::ElementId>, (picture, name, what): (&'static str, &'static str, &'static str), act: Act, on: bool, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let prefs = &self.model.read(cx).prefs;
        let labels = if matches!(act, Act::Deck(..)) { prefs.dj_labels } else { prefs.dj_middle };
        let ink = if on { theme::on_accent() } else { theme::text() };
        let key = self.key_cap(act, on, cx);
        let gap = px(if self.desk.tight { 6. } else { 9. });
        let face = || div().flex().items_center().gap(gap);
        let text = |size: f32| label(name, size, FontWeight::SEMIBOLD, ink);
        div()
            .id(id)
            .flex_1()
            .h(px(self.desk.button_h))
            .rounded(px(12.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(if self.desk.short { 2. } else { 4. }))
            .line_height(relative(1.15))
            .cursor_pointer()
            .bg(if on { theme::accent() } else { theme::selected() })
            .when(!on, |d| d.hover(|s| s.bg(theme::track())))
            .tooltip(super::tip(what))
            .map(|d| match labels {
                DjLabels::Icons => d.child(face().child(icon(picture, 18., ink)).children(key)),
                DjLabels::Names if self.desk.close => d.children(key).child(text(11.)),
                DjLabels::Names => d.child(face().child(text(12.)).children(key)),
            })
    }

    fn low_h(&self) -> f32 {
        if self.desk.close { 42. } else if self.desk.short { LOW_H } else { BUTTON_H }
    }

    fn cues(&self, deck: usize, view: &DeckView, which: std::ops::Range<usize>, cx: &mut Context<Self>) -> gpui::Div {
        let icons = self.model.read(cx).prefs.dj_labels == DjLabels::Icons;
        div().flex_grow(if self.desk.tight { 3.5 } else { 3. }).flex_basis(px(0.)).flex().gap(px(GAP)).children(which.map(|cue| {
            let set = view.cues[cue].is_some();
            let key = self.key_cap(Act::Deck(deck, Do::Cue(cue)), false, cx);
            let number = (icons && key.is_none()).then(|| label((cue + 1).to_string(), 12., FontWeight::SEMIBOLD, theme::text_2()));
            div()
                .id(("dj-cue", deck * CUES + cue))
                .flex_1()
                .h(px(self.low_h()))
                .rounded(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(if self.desk.close { 3. } else { GAP }))
                .when(self.desk.close, |d| d.flex_col_reverse().line_height(relative(1.15)))
                .cursor_pointer()
                .bg(theme::selected())
                .hover(|s| s.bg(theme::track()))
                .tooltip(super::tip(if set { "Jump to this cue. Right-click removes it" } else { "Mark this spot as a cue" }))
                .map(|d| {
                    let ink = if set { theme::accent() } else { theme::text_2() };
                    if icons { d.child(icon("cue", 15., ink)) } else { d.child(label(format!("Cue {}", cue + 1), if self.desk.close { 11. } else { 12. }, FontWeight::SEMIBOLD, ink)) }
                })
                .children(number)
                .children(key)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.turn_booth(cx, |b| b.press_cue(deck, cue))))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.turn_booth(cx, |b| b.clear_cue(deck, cue))))
        }))
    }

    fn loop_length(&self, deck: usize, view: &DeckView, cx: &mut Context<Self>) -> gpui::Div {
        let step = |longer: bool, cx: &mut Context<Self>| {
            let (name, what, key) = if longer { ("plus", "Longer loop", Do::Longer) } else { ("minus", "Shorter loop", Do::Shorter) };
            div()
                .id((name, deck))
                .h_full()
                .flex_1()
                .rounded(px(12.))
                .flex()
                .when(longer, |d| d.flex_row_reverse())
                .when(self.desk.close, |d| d.flex_col())
                .items_center()
                .justify_center()
                .gap(px(if self.desk.close { 3. } else { GAP }))
                .cursor_pointer()
                .hover(|s| s.bg(theme::track()))
                .tooltip(super::tip(what))
                .children(self.key_cap(Act::Deck(deck, key), false, cx))
                .child(icon(name, 13., theme::text_2()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.turn_booth(cx, |b| b.resize_loop(deck, longer))))
        };
        let ink = if view.loop_beats > 0 { theme::accent() } else { theme::text() };
        div()
            .flex_grow(2.)
            .flex_basis(px(0.))
            .h(px(self.low_h()))
            .rounded(px(12.))
            .bg(theme::selected())
            .flex()
            .items_center()
            .child(step(false, cx))
            .child(div().w(px(22.)).flex_none().flex().justify_center().child(label(view.loop_size.to_string(), 14., FontWeight::BOLD, ink)))
            .child(step(true, cx))
    }

    fn deck_controls(&self, deck: usize, view: &View, cx: &mut Context<Self>) -> impl IntoElement {
        let (d, right) = (&view.decks[deck], deck == 1);
        let play = if d.playing { ("pause", "Pause", "Pause") } else { ("play", "Play", "Play") };
        let bass = if d.no_bass { ("bass-off", "No bass", "Bring the bass back") } else { ("bass", "Bass", "Cut the bass") };
        let key = |what: Do| Act::Deck(deck, what);
        let buttons = [
            self.control(("dj-play", deck), play, key(Do::Play), d.playing, cx).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.toggle_deck(deck, cx))),
            self.control(("dj-sync", deck), ("metronome", "Match", "Match the other song's beat"), key(Do::Match), d.sync, cx)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.turn_booth(cx, |b| b.toggle_sync(deck)))),
            self.control(("dj-loop", deck), ("repeat", "Loop", "Repeat the last beats"), key(Do::Loop), d.loop_beats > 0, cx)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.turn_booth(cx, |b| b.toggle_loop(deck)))),
            self.control(("dj-bass", deck), bass, key(Do::Bass), d.no_bass, cx)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.turn_booth(cx, |b| b.toggle_bass(deck)))),
        ];
        let speed = two_way(("dj-speed", deck), &self.desk.sliders[deck][0], ((d.speed - 1.) / self.speed_span(cx)).clamp(-1., 1.)).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                if e.click_count == 2 {
                    this.turn_booth(cx, |b| b.set_speed(deck, 1.));
                } else {
                    this.desk.hold = Some(Hold::Speed(deck));
                    this.pull(e.position, cx);
                }
            }),
        );
        let filter = self.tone(deck, Knob::Filter, d.filter, cx);
        let more = self.model.read(cx).prefs.dj_more.then(|| self.more_tools(deck, d, cx));
        let volume = more.is_some().then(|| self.tone(deck, Knob::Volume, d.volume, cx));
        let labels = self.model.read(cx).prefs.dj_labels;
        let row = |(picture, name): (&'static str, &'static str)| {
            div().h(px(20.)).flex().items_center().gap(px(10.)).child(
                div()
                    .id((picture, deck))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .tooltip(super::tip("Double-click the slider to reset it"))
                    .child(match labels {
                        DjLabels::Icons => icon(picture, 16., theme::text_2()).into_any_element(),
                        DjLabels::Names => div().w(px(38.)).child(label(name, 12., FontWeight::SEMIBOLD, theme::text_2())).into_any_element(),
                    }),
            )
        };
        let across = || div().flex().gap(px(8.)).when(right, |d| d.flex_row_reverse());
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(8.))
            .child(across().children(buttons))
            .child(across().child(self.cues(deck, d, 0..CUES_SHOWN, cx)).child(self.loop_length(deck, d, cx)))
            .children(more)
            .child(
                row(("speed", "Speed"))
                    .children(self.key_cap(key(Do::Slower), false, cx))
                    .child(speed)
                    .children(self.key_cap(key(Do::Faster), false, cx))
                    .child(div().w(px(44.)).flex_none().flex().justify_end().child(label(speed_name(d.speed), 12., FontWeight::SEMIBOLD, theme::text()))),
            )
            .child(row(("filter", "Filter")).child(filter).when_some(volume, |r, slider| r.child(label("Volume", 12., FontWeight::SEMIBOLD, theme::text_2())).child(slider)))
    }

    fn tone(&self, deck: usize, knob: Knob, v: f32, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let (id, cell) = ((knob.name(), deck), &self.desk.sliders[deck][slider_of(knob)]);
        let rest = if knob == Knob::Volume { 1. } else { 0. };
        let slider = if knob == Knob::Volume { slide(id, cell, v, 0.) } else { two_way(id, cell, v) };
        slider.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                if e.click_count == 2 {
                    this.turn_booth(cx, |b| b.turn_knob(deck, knob, rest));
                } else {
                    this.desk.hold = Some(Hold::Tone(deck, knob));
                    this.pull(e.position, cx);
                }
            }),
        )
    }

    fn more_tools(&self, deck: usize, d: &DeckView, cx: &mut Context<Self>) -> gpui::Div {
        let across = || div().flex().gap(px(8.)).when(deck == 1, |d| d.flex_row_reverse());
        let press = |id: &'static str, face, what: Do, on: bool, cx: &mut Context<Self>| {
            self.control((id, deck), face, Act::Deck(deck, what), on, cx)
                .h(px(self.low_h()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.press_deck(deck, what, cx)))
        };
        let hop = |can: bool| move |b: gpui::Stateful<gpui::Div>| if can { b } else { b.opacity(0.4) };
        let hops = div()
            .flex_grow(2.)
            .flex_basis(px(0.))
            .flex()
            .gap(px(GAP))
            .child(press("dj-back", ("hop-back", "Back", "Jump 4 beats back"), Do::Back, false, cx).map(hop(d.can_hop[0])))
            .child(press("dj-ahead", ("hop-ahead", "Skip", "Jump 4 beats ahead"), Do::Forward, false, cx).map(hop(d.can_hop[1])));
        let extra = across()
            .child(press("dj-lock", ("pitch", "Keep pitch", "Change the speed without changing the pitch"), Do::Lock, d.lock, cx))
            .child(press("dj-phones", ("headphones", "Headphones", "Hear this deck in your headphones"), Do::Ahead, d.ahead, cx));
        let tones: Vec<_> = TONES.into_iter().zip(d.tones).map(|((knob, name), v)| {
            div().flex_1().flex().items_center().gap(px(7.)).child(label(name, 12., FontWeight::SEMIBOLD, theme::text_2())).child(self.tone(deck, knob, v, cx))
        }).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(across().child(self.cues(deck, d, CUES_SHOWN..CUES, cx)).child(hops))
            .child(extra)
            .child(div().h(px(20.)).flex().items_center().gap(px(14.)).children(tones))
    }

    fn made_pads(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let m = self.model.read(cx);
        let most = if m.prefs.dj_more { 9 } else { 3 };
        let made: Vec<_> = m.made.iter().filter(|e| e.effect.is_ok()).take(most).map(|e| (Act::Made(e.id), e.name().to_owned(), e.on)).collect();
        let keyed = |act: Act, on: bool, cx: &Context<Self>| self.key_cap(act, on, cx);
        made.chunks(3)
            .map(|row| {
                div().flex().gap(px(8.)).children(row.iter().map(|(act, name, on)| {
                    let (act, on) = (*act, *on);
                    let ink = if on { theme::on_accent() } else { theme::text() };
                    div()
                        .id(SharedString::from(format!("dj-{act:?}")))
                        .flex_1()
                        .min_w_0()
                        .min_h(px(self.low_h()))
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(12.))
                        .flex()
                        .when(self.desk.close, |d| d.flex_col_reverse())
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .line_height(relative(1.15))
                        .cursor_pointer()
                        .bg(if on { theme::accent() } else { theme::selected() })
                        .when(!on, |d| d.hover(|s| s.bg(theme::track())))
                        .child(label(name.clone(), if self.desk.close { 11. } else { 12. }, FontWeight::SEMIBOLD, ink).text_center())
                        .children(keyed(act, on, cx))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            let on = this.model.read(cx).effect_on(act);
                            this.press_effect(act, !on, cx);
                        }))
                }))
            })
            .collect()
    }

    fn booth_pads(&self, view: &View, in_a_row: bool, cx: &mut Context<Self>) -> gpui::Div {
        let fx = self.model.read(cx).fx;
        let names_only = self.model.read(cx).prefs.dj_middle == DjLabels::Names && !self.desk.close;
        let mut pads: Vec<AnyElement> = Pad::ALL
            .into_iter()
            .enumerate()
            .map(|(i, pad)| {
                self.control(("dj-pad", i), (pad.icon(), pad.name(), pad.name()), Act::Pad(i), fx.on(pad), cx)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let on = this.model.read(cx).effect_on(Act::Pad(i));
                            this.press_effect(Act::Pad(i), !on, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let brake = self
            .control("dj-brake", ("brake", "Brake", "Both records slow to a stop"), Act::Brake, view.brake, cx)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.turn_booth(cx, |b| {
                    let on = b.view().brake;
                    b.set_brake(!on);
                })
            }));
        let slide = self
            .control("dj-slide", ("slide", "Slide over", "Fade over to the other song"), Act::Slide, view.sliding, cx)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.slide_fader(cx)));
        let row = || div().flex().gap(px(8.));
        if in_a_row {
            pads.extend([brake.into_any_element(), slide.into_any_element()]);
            return div().flex().flex_col().gap(px(8.)).child(row().children(pads)).children(self.made_pads(cx));
        }
        let last: Vec<AnyElement> = pads.split_off(3);
        div()
            .w(px(match (names_only, self.desk.tight) {
                (true, _) => 348.,
                (false, true) => TIGHT_PADS_W,
                (false, false) => PADS_W,
            }))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(row().children(pads))
            .child(row().children(last))
            .children(self.made_pads(cx))
            .child(row().child(brake).child(slide))
    }

    fn stage_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let small = self.desk.short;
        let taping = self.model.read(cx).sets.taping.is_some();
        let more = self.model.read(cx).prefs.dj_more;
        let ink = |on: bool| if on { theme::danger_text() } else { theme::text_2() };
        let button = |id: &'static str, picture: &'static str, name: &'static str| {
            let on = id == "dj-record" && taping;
            div()
                .id(id)
                .h(px(32.))
                .px(px(12.))
                .rounded(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .bg(theme::selected())
                .hover(|s| s.bg(theme::track()))
                .cursor_pointer()
                .occlude()
                .child(icon(picture, 13., ink(on)))
                .when(small, |d| d.tooltip(super::tip(name)))
                .when(!small, |d| d.child(label(name, 13., FontWeight::SEMIBOLD, theme::text())))
        };
        div()
            .flex()
            .flex_none()
            .justify_end()
            .when(small, |d| d.absolute().top_0().right_0().flex_wrap().w(px(82.)))
            .gap(px(8.))
            .child(button("dj-record", "record", if taping { "Stop and keep the mix" } else { "Record mix" }).on_click(cx.listener(|this, _, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.toggle_taping(cx);
                    cx.notify();
                })
            })))
            .child(button("dj-tools", "more", if more { "Fewer tools" } else { "More tools" }).on_click(cx.listener(|this, _, _, cx| this.dj_pref(|p| p.dj_more = !p.dj_more, cx))))
            .child(button("dj-more", "gear", "Deck settings").on_click(cx.listener(|this, _, _, cx| this.show_dj_settings(true, cx))))
            .child(button("dj-close", "close", "Stop mixing").on_click(cx.listener(|this, _, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.close_dj();
                    cx.notify();
                })
            })))
    }
}

fn slider_of(knob: Knob) -> usize {
    match knob {
        Knob::High => 2,
        Knob::Mid => 3,
        Knob::Bass => 4,
        Knob::Volume => 5,
        _ => 1,
    }
}

fn wave_strip(b: Bounds<Pixels>, d: &DeckView, late: f64, loud: f32, window: &mut Window) {
    let step = b.size.width / SHOWN / d.speed;
    let needle = b.origin.x + b.size.width * NEEDLE;
    let start = needle - step * (BEFORE as f32 + d.wave_from + (f64::from(d.rate) * late / BLOCK_SECONDS) as f32);
    let middle = b.origin.y + b.size.height / 2.;
    let tone = |a: Rgba, k: f32| {
        let c = theme::text_3();
        Rgba { r: c.r + (a.r - c.r) * loud, g: c.g + (a.g - c.g) * loud, b: c.b + (a.b - c.b) * loud, a: k }
    };
    window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
        for (i, [level, bass]) in d.wave.into_iter().enumerate() {
            let x = start + step * i as f32;
            for (v, color) in [(level, tone(theme::accent(), 0.4)), (bass, tone(theme::accent(), 1.))] {
                let h = (b.size.height - px(6.)) * (f32::from(v) / 255.).powi(2);
                if v > 0 {
                    window.paint_quad(fill(Bounds::new(point(x, middle - h / 2.), size(step, h)), color));
                }
            }
        }
        for ahead in d.cues.iter().flatten() {
            let x = needle + step * ((f64::from(*ahead) - f64::from(d.rate) * late) / BLOCK_SECONDS) as f32;
            window.paint_quad(fill(Bounds::new(point(x - px(1.), b.origin.y), size(px(2.), b.size.height)), theme::text()));
            window.paint_quad(fill(Bounds::new(point(x - px(1.), b.origin.y), size(px(9.), px(7.))), theme::text()).corner_radii(px(2.)));
        }
        if d.bpm.is_some() {
            let beat = step * (d.beat_seconds / BLOCK_SECONDS) as f32;
            let now = d.beats + f64::from(d.rate) * late / d.beat_seconds;
            let first = -((needle - b.origin.x) / beat).floor() as i32;
            let last = ((b.origin.x + b.size.width - needle) / beat).ceil() as i32;
            for k in first..=last {
                let x = needle + beat * (f64::from(k) + now.ceil() - now) as f32;
                window.paint_quad(fill(Bounds::new(point(x, b.origin.y), size(px(1.), b.size.height)), gpui::rgba(0xffffff40)));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_the_record_reads_both_ways_across_the_seam() {
        assert!((turn_between(0.1, -0.1) - 0.2).abs() < 1e-5);
        assert!((turn_between(-3.1, 3.1) - (TAU - 6.2)).abs() < 1e-5);
        assert_eq!([1., 1.02, 0.955].map(speed_name), ["0%", "+2.0%", "-4.5%"]);
        assert!((wave_seconds(0.5, 1.) - 1.877).abs() < 0.01 && wave_seconds(-0.5, 2.) < -3.7);
        assert_eq!([heard(0.), heard(0.5), heard(1.)], [[1., 0.], [1., 1.], [0., 1.]]);
    }
}
