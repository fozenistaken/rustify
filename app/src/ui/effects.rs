use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Bounds, Context, FontWeight, IntoElement, MouseButton, ParentElement, Pixels, Point, Styled, div, prelude::*, relative};

use super::dj_keys::Act;
use super::player_bar::{fraction, measure};
use super::shell::Shell;
use super::side::{DEV_HEAD, DEV_PAD, Side, rail_button};
use super::zoom::px;
use super::{Model, label, theme};
use crate::effects::{self, dsp::Pad};
use crate::nav::Route;

const PAD_H: f32 = 48.;
const PAD_GAP: f32 = 8.;
const PART_GAP: f32 = 18.;
const FILTER_H: f32 = 20.;
const KNOB: f32 = 12.;
const TAP: Duration = Duration::from_millis(250);
pub(super) const VISIBLE: f32 = 2. * DEV_PAD + DEV_HEAD + 2. * PAD_H + PAD_GAP + PART_GAP + FILTER_H;

#[derive(Default)]
pub(super) struct Controls {
    filter: Rc<Cell<Bounds<Pixels>>>,
    pub(super) dragging: bool,
}

pub(super) type Held = [Option<(Instant, bool)>; 6];

pub(super) fn filter_at(fraction: f32) -> f32 {
    let v = fraction * 2. - 1.;
    if v.abs() < 0.06 { 0. } else { v }
}

pub(super) fn two_way(id: impl Into<gpui::ElementId>, cell: &Rc<Cell<Bounds<Pixels>>>, v: f32) -> gpui::Stateful<gpui::Div> {
    let at = (v + 1.) / 2.;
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
                div().absolute().h_full().left(relative(at.min(0.5))).w(relative((at - 0.5).abs())).rounded(px(2.)).bg(theme::accent()),
            ),
        )
        .child(
            div()
                .absolute()
                .left(relative(at))
                .ml(px(-KNOB / 2.))
                .size(px(KNOB))
                .rounded_full()
                .bg(if v == 0. { theme::text() } else { theme::accent() }),
        )
}

impl Model {
    pub fn fx_changed(&mut self) {
        self.fx.eq = if self.prefs.eq_off { Default::default() } else { self.prefs.eq };
        effects::set(self.fx);
        effects::arm(self.fx_open || self.fx.active() || self.dj.is_some() || *self.history.current() == Route::Equalizer);
    }

    pub fn toggle_fx(&mut self) {
        if self.fx_open {
            self.close_fx();
        } else if effects::AVAILABLE {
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

    pub fn set_pad(&mut self, pad: usize, on: bool) {
        self.fx.pads[pad] = on;
        self.fx_changed();
    }
}

impl Shell {
    fn pad_key(&self, key: &str, cx: &Context<Self>) -> Option<usize> {
        let digit = || key.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|n| *n < Pad::ALL.len());
        match self.deck_act(key, cx) {
            Some(Act::Pad(pad)) => Some(pad),
            Some(_) => None,
            None => digit().filter(|_| self.model.read(cx).fx_open),
        }
    }

    pub(super) fn pad_down(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(pad) = self.pad_key(key, cx) else { return false };
        let was = self.model.read(cx).fx.pads[pad];
        self.pads_held[pad] = Some((Instant::now(), was));
        self.set_pad(pad, !was, cx);
        true
    }

    pub(super) fn pad_up(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(pad) = self.pad_key(key, cx) else { return };
        if let Some((since, was)) = self.pads_held.get_mut(pad).and_then(Option::take)
            && since.elapsed() > TAP
        {
            self.set_pad(pad, was, cx);
        }
    }

    pub(super) fn release_pads(&mut self, cx: &mut Context<Self>) {
        for pad in 0..self.pads_held.len() {
            if let Some((_, was)) = self.pads_held[pad].take() {
                self.set_pad(pad, was, cx);
            }
        }
    }

    fn set_pad(&mut self, pad: usize, on: bool, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.set_pad(pad, on);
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
        let (fx, keys) = (m.fx, !m.prefs.hide_shortcuts);
        let row = |from: usize, cx: &mut Context<Self>| {
            div().flex().gap(px(PAD_GAP)).children(Pad::ALL.into_iter().enumerate().skip(from).take(3).map(|(i, pad)| {
                let on = fx.on(pad);
                div()
                    .id(("fx-pad", i))
                    .flex_1()
                    .h(px(PAD_H))
                    .rounded(px(12.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if on { theme::accent() } else { theme::selected() })
                    .when(!on, |d| d.hover(|s| s.bg(theme::track())))
                    .child(label(pad.name(), 12., FontWeight::SEMIBOLD, if on { theme::on_accent() } else { theme::text() }))
                    .when(keys, |d| d.child(label((i + 1).to_string(), 11., FontWeight::SEMIBOLD, if on { theme::on_accent() } else { theme::text_3() })))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.model.update(cx, |m, cx| {
                                m.set_pad(i, !m.fx.pads[i]);
                                cx.notify();
                            })
                        }),
                    )
            }))
        };
        div().flex().flex_col().gap(px(PAD_GAP)).child(row(0, cx)).child(row(3, cx))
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
        super::library::rising("side-fx-h", open, VISIBLE, body)
    }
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
        if !effects::AVAILABLE {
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
