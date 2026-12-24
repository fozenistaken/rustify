use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Bounds, Context, FontWeight, IntoElement, MouseButton, ParentElement, Pixels, Point, Styled, div, prelude::*, relative};

use super::dj_keys::Act;
use super::player_bar::{fraction, measure};
use super::pull::Pull;
use super::shell::Shell;
use super::side::{DEV_HEAD, DEV_PAD, Side, rail_button};
use super::zoom::px;
use super::{Model, label, theme};
use crate::effects::{self, dsp::Pad};

const PAD_H: f32 = 48.;
const PAD_GAP: f32 = 8.;
const PART_GAP: f32 = 18.;
const FILTER_H: f32 = 20.;
const KNOB: f32 = 12.;
const TAP: Duration = Duration::from_millis(250);
const VISIBLE: f32 = 2. * DEV_PAD + DEV_HEAD + 2. * PAD_H + PAD_GAP + PART_GAP + FILTER_H;
const ROWS_MOST: usize = 3;
const SILENCE_NOTICE: Duration = Duration::from_secs(8);
const SILENCE_AGAIN: Duration = Duration::from_secs(60);

fn made_h(m: &Model) -> f32 {
    (m.made.len() / 3 + 1).min(ROWS_MOST) as f32 * (PAD_H + PAD_GAP)
}

pub(super) fn visible(m: &Model) -> f32 {
    VISIBLE + made_h(m)
}

#[derive(Default)]
pub(super) struct Controls {
    filter: Rc<Cell<Bounds<Pixels>>>,
    pub(super) dragging: bool,
}

pub(super) type Held = Vec<(Act, Instant, bool)>;

pub(super) fn filter_at(fraction: f32) -> f32 {
    let v = fraction * 2. - 1.;
    if v.abs() < 0.06 { 0. } else { v }
}

pub(super) fn two_way(id: impl Into<gpui::ElementId>, cell: &Rc<Cell<Bounds<Pixels>>>, v: f32) -> gpui::Stateful<gpui::Div> {
    slide(id, cell, (v + 1.) / 2., 0.5)
}

pub(super) fn slide(id: impl Into<gpui::ElementId>, cell: &Rc<Cell<Bounds<Pixels>>>, at: f32, rest: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .flex_1()
        .h(px(FILTER_H))
        .flex()
        .items_center()
        .cursor_pointer()
        .child(measure(cell))
        .child(
            div().relative().w_full().h(px(4.)).rounded(px(2.)).bg(theme::track()).child(
                div().absolute().h_full().left(relative(at.min(rest))).w(relative((at - rest).abs())).rounded(px(2.)).bg(theme::accent()),
            ),
        )
        .child(
            div()
                .absolute()
                .left(relative(at))
                .ml(px(-KNOB / 2.))
                .size(px(KNOB))
                .rounded_full()
                .bg(if at == rest { theme::text() } else { theme::accent() }),
        )
}

impl Model {
    pub fn fx_changed(&mut self) {
        self.fx.eq = if self.prefs.eq_off { Default::default() } else { self.prefs.eq };
        let params = self.fx.with(self.made.iter().filter(|m| m.on).filter_map(|m| m.effect.clone().ok()));
        effects::set(params);
        effects::arm(self.fx_open || params.active() || self.dj.is_some() || self.pull.is_some());
    }

    pub fn watch_for_silence(&mut self, cx: &mut Context<Self>) {
        if !(effects::deaf() && self.playback.playing()) {
            self.deaf_since = None;
        } else if self.deaf_since.get_or_insert_with(Instant::now).elapsed() > SILENCE_NOTICE {
            self.deaf_since = Some(Instant::now() + SILENCE_AGAIN);
            self.show_notice("Rustify can't hear its player. Allow it under System Audio Recording in your Mac's Privacy settings".into(), cx);
        }
    }

    pub fn toggle_fx(&mut self) {
        if self.fx_open {
            self.close_fx();
        } else if effects::available() {
            self.devices_open = false;
            self.fx_open = true;
            self.open_side_for_sheet();
            self.fx_changed();
        }
    }

    pub fn close_fx(&mut self) {
        if std::mem::take(&mut self.fx_open) {
            self.close_side_for_sheet();
            self.fx_changed();
        }
    }

    pub(super) fn effect_on(&self, act: Act) -> bool {
        match act {
            Act::Pad(pad) => self.fx.pads[pad],
            Act::Made(id) => self.effect(id).is_some_and(|m| m.on),
            _ => false,
        }
    }

    pub(super) fn set_effect(&mut self, act: Act, on: bool) {
        match act {
            Act::Pad(pad) => self.fx.pads[pad] = on,
            Act::Made(id) => self.made.iter_mut().filter(|m| m.id == id).for_each(|m| m.on = on),
            _ => {}
        }
        self.fx_changed();
    }
}

impl Shell {
    fn pad_key(&self, key: &str, cx: &Context<Self>) -> Option<Act> {
        let m = self.model.read(cx);
        let effect = |act: &Act| matches!(act, Act::Pad(_) | Act::Made(_));
        if self.at_booth(cx) {
            return self.deck_act(key, cx).filter(effect);
        }
        let digit = key.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|n| *n < Pad::ALL.len());
        digit.map(Act::Pad).or_else(|| super::dj_keys::act_of(&m.prefs, key).filter(|a| matches!(a, Act::Made(_)))).filter(|_| m.fx_open)
    }

    pub(super) fn pad_down(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(pad) = self.pad_key(key, cx) else { return false };
        self.hold_effect(pad, cx);
        true
    }

    pub(super) fn hold_effect(&mut self, pad: Act, cx: &mut Context<Self>) {
        let was = self.model.read(cx).effect_on(pad);
        self.pads_held.push((pad, Instant::now(), was));
        self.press_effect(pad, !was, cx);
    }

    pub(super) fn pad_up(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(pad) = self.pad_key(key, cx) {
            self.let_effect_go(pad, cx);
        }
    }

    pub(super) fn let_effect_go(&mut self, pad: Act, cx: &mut Context<Self>) {
        let held = self.pads_held.iter().position(|(act, ..)| *act == pad).map(|i| self.pads_held.remove(i));
        if let Some((_, since, was)) = held
            && since.elapsed() > TAP
        {
            self.press_effect(pad, was, cx);
        }
    }

    pub(super) fn release_pads(&mut self, cx: &mut Context<Self>) {
        for (pad, _, was) in std::mem::take(&mut self.pads_held) {
            self.press_effect(pad, was, cx);
        }
    }

    pub(super) fn press_effect(&mut self, act: Act, on: bool, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.set_effect(act, on);
            cx.notify();
        });
    }
}

impl Side {
    fn turn(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Model)) {
        self.model.update(cx, |m, cx| {
            change(m);
            m.fx_changed();
            cx.notify();
        });
    }

    fn set_filter(&self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let v = filter_at(fraction(self.controls.filter.get(), at));
        self.turn(cx, |m| m.fx.filter = v);
    }

    fn pads(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let m = self.model.read(cx);
        let made_h = made_h(m);
        let standard = Pad::ALL.into_iter().enumerate().map(|(i, pad)| (Act::Pad(i), pad.name().to_owned(), (i + 1).to_string(), true));
        let made = m.made.iter().map(|e| {
            let act = Act::Made(e.id);
            (act, e.name().to_owned(), super::dj_keys::key_name(&super::dj_keys::key_of(&m.prefs, act)).to_string(), e.effect.is_ok())
        });
        let keys = !m.prefs.hide_shortcuts;
        let mut tiles: Vec<AnyElement> = standard.chain(made).map(|(act, name, key, works)| {
            let on = works && m.effect_on(act);
            let ink = if on { theme::on_accent() } else if works { theme::text() } else { theme::danger_text() };
            let edit = if let Act::Made(id) = act { Some(id) } else { None };
            tile(act)
                .bg(if on { theme::accent() } else { theme::selected() })
                .when(!on, |d| d.hover(|s| s.bg(theme::track())))
                .child(label(name.clone(), if name.chars().count() > 11 { 10. } else { 12. }, FontWeight::SEMIBOLD, ink).text_center().line_height(relative(1.1)))
                .when(keys && !key.is_empty(), |d| d.child(label(key, 11., FontWeight::SEMIBOLD, if on { theme::on_accent() } else { theme::text_3() })))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    this.model.update(cx, |m, cx| {
                        match edit.filter(|_| !works) {
                            Some(id) => m.toggle_pull(Pull::Effect(id)),
                            None => m.set_effect(act, !m.effect_on(act)),
                        }
                        cx.notify();
                    })
                }))
                .children(edit.map(|id| {
                    div()
                        .id(("fx-edit", id))
                        .absolute()
                        .top_0()
                        .right_0()
                        .p(px(5.))
                        .rounded(px(12.))
                        .hover(|s| s.bg(gpui::rgba(0xffffff29)))
                        .tooltip(super::tip("Change this effect"))
                        .child(super::icon("edit", 10., ink))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.model.update(cx, |m, cx| {
                                m.toggle_pull(Pull::Effect(id));
                                cx.notify();
                            })
                        }))
                }))
                .into_any_element()
        }).collect();
        let mut made = tiles.split_off(Pad::ALL.len());
        made.push(
            tile(Act::Load)
                .bg(theme::card())
                .hover(|s| s.bg(theme::selected()))
                .child(super::icon("plus", 14., theme::text_2()))
                .child(label("New", 11., FontWeight::SEMIBOLD, theme::text_2()))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    let copied = cx.read_from_clipboard().and_then(|c| c.text()).and_then(|t| crate::made::read_code(&t));
                    this.model.update(cx, |m, cx| {
                        match copied.filter(|(_, text)| !m.made.iter().any(|e| e.text == *text)) {
                            Some((name, text)) => m.add_effect(&name, &text, true),
                            None => m.new_effect(),
                        }
                        cx.notify();
                    })
                }))
                .into_any_element(),
        );
        let grid = |tiles: Vec<AnyElement>| div().flex().flex_wrap().gap(px(PAD_GAP)).children(tiles);
        div()
            .flex()
            .flex_col()
            .gap(px(PAD_GAP))
            .child(grid(tiles))
            .child(div().id("fx-made").h(px(made_h - PAD_GAP)).overflow_y_scroll().child(grid(made)))
    }

    fn filter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let v = self.model.read(cx).fx.filter;
        let track = two_way("fx-filter", &self.controls.filter, v)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        this.turn(cx, |m| m.fx.filter = 0.);
                    } else {
                        this.controls.dragging = true;
                        this.set_filter(e.position, cx);
                    }
                }),
            );
        div().h(px(FILTER_H)).flex().items_center().gap(px(14.)).child(label("Filter", 13., FontWeight::SEMIBOLD, theme::text())).child(track)
    }

    pub(super) fn drag_controls(&mut self, at: Point<Pixels>, released: bool, cx: &mut Context<Self>) {
        if self.controls.dragging && !released {
            self.set_filter(at, cx);
        }
        self.controls.dragging &= !released;
    }

    pub(super) fn effects_sheet(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.model.read(cx).fx_open;
        let head = div().h(px(DEV_HEAD)).flex().items_center().justify_between().child(label("Effects", 13., FontWeight::BOLD, theme::text())).child(
            rail_button("fx-close", "close", false).on_click(cx.listener(|this, _, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.close_fx();
                    cx.notify();
                })
            })),
        );
        let body = div()
            .w_full()
            .p(px(DEV_PAD))
            .pb(px(DEV_PAD + super::library::RISE_JOIN))
            .bg(theme::bar())
            .flex()
            .flex_col()
            .child(head)
            .child(self.pads(cx))
            .child(div().h(px(PART_GAP)).flex_none())
            .child(self.filter(cx));
        super::library::rising("side-fx-h", open, visible(self.model.read(cx)), body)
    }
}

fn tile(act: Act) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::SharedString::from(format!("fx-{act:?}")))
        .relative()
        .w(px((super::shell::SIDE_W - 2. * DEV_PAD - 2. * PAD_GAP) / 3. - 0.01))
        .h(px(PAD_H))
        .px(px(6.))
        .rounded(px(12.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .cursor_pointer()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_rests_exactly_in_the_middle() {
        assert_eq!([filter_at(0.), filter_at(0.51), filter_at(1.)], [-1., 0., 1.]);
    }

    #[test]
    fn only_one_sheet_is_open() {
        if !effects::available() {
            return;
        }
        let (tx, _rx) = async_channel::unbounded();
        let mut m = Model::new(tx);
        m.side_open = false;
        m.toggle_devices();
        m.toggle_fx();
        assert_eq!((m.devices_open, m.fx_open, m.side_open), (false, true, true));
        m.toggle_devices();
        assert_eq!((m.devices_open, m.fx_open), (true, false));
        m.close_devices();
        assert!(!m.side_open, "the panel folds again when it was only opened for a sheet");
    }
}
