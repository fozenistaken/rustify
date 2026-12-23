use gpui::AnimationExt;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, Image, IntoElement, ParentElement, Pixels, Render,
    Styled, Window, div, prelude::*,
};

use super::library::{RAIL_W, side_frame};
use super::leave::Leavings;
use super::{Model, SideTab, art, icon, label, theme};
use super::zoom::{px, unpx};
use crate::backend::Request;
use crate::player::QueueEntry;
use crate::queue::Held;


const QUEUED: &str = "Next in queue";
pub(super) const DEV_HEAD: f32 = 36.;
pub(super) const DEV_PAD: f32 = 16.;
const DEV_ROW: f32 = 52.;
const DEV_MAX: f32 = 320.;

const TABS: [(SideTab, &str); 3] = [(SideTab::Playing, "Playing"), (SideTab::Queue, "Queue"), (SideTab::Recent, "Recent")];

pub(super) fn devices_visible(m: &Model) -> f32 {
    let rows = m.devices.len().max(2) as f32;
    2. * DEV_PAD + (DEV_HEAD + rows * DEV_ROW).min(DEV_MAX) + m.jam_h.get()
}

pub fn group_queue(upcoming: &[QueueEntry]) -> Vec<(&'static str, Vec<&QueueEntry>)> {
    let mut groups: Vec<(&'static str, Vec<&QueueEntry>)> = Vec::new();
    for q in upcoming {
        let title = match q.source.as_str() {
            "queue" => QUEUED,
            "autoplay" => "Next up",
            _ => "Next from",
        };
        match groups.iter_mut().find(|(t, _)| *t == title) {
            Some((_, list)) => list.push(q),
            None => groups.push((title, vec![q])),
        }
    }
    groups
}

pub(super) fn rail_button(id: &'static str, name: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(theme::raised()))
        .child(super::icon(name, 18., if on { theme::accent() } else { theme::text_2() }))
}

#[derive(Clone, Copy)]
enum Tap {
    Play,
    Skip(usize),
    Held(usize),
    Gone(usize),
}

struct Row {
    image: Option<Arc<Image>>,
    title: String,
    artist: String,
    uri: String,
    tap: Tap,
}

struct HeldDrag {
    index: usize,
    name: gpui::SharedString,
}

pub(super) struct DragGhost(pub(super) gpui::SharedString);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px(px(12.)).py(px(8.)).rounded(px(10.)).bg(theme::raised()).child(label(self.0.clone(), 13., FontWeight::SEMIBOLD, theme::text()))
    }
}

pub struct Side {
    pub(super) model: Entity<Model>,
    was_open: bool,
    moved: Option<std::time::Instant>,
    last_tab: SideTab,
    came_from: f32,
    held_gone: Leavings<Held>,
    held_rows: Rc<RefCell<Vec<Pixels>>>,
    pub(super) controls: super::effects::Controls,
    pub(super) records: super::dj_crate::Crate,
}

const FOLD_TOP: f32 = 18.;
const ART: f32 = 256.;
const ART_TOP: f32 = 72.;
const RAIL_ART: f32 = 28.;
const RAIL_ART_TOP: f32 = FOLD_TOP + 36. + 8. + 1. + 8. + 4.;
const MORPH_MS: u128 = 700;

impl Side {
    pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let was_open = model.read(cx).side_open;
        let last_tab = model.read(cx).side_tab;
        let records = super::dj_crate::Crate::new(cx);
        Self {
            model,
            was_open,
            moved: None,
            last_tab,
            came_from: 0.,
            held_gone: Leavings::default(),
            held_rows: Rc::default(),
            controls: Default::default(),
            records,
        }
    }

    fn tabs(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.model.read(cx).side_tab;
        let at = TABS.iter().position(|(t, _)| *t == current).unwrap_or(0);
        let items: Vec<(gpui::SharedString, super::pills::OnPick)> = TABS
            .iter()
            .map(|&(tab, name)| {
                let pick: super::pills::OnPick = Box::new(cx.listener(move |this, _, _, cx| {
                    this.model.update(cx, |m, cx| {
                        if m.side_tab == tab {
                            m.close_side();
                            cx.notify();
                            return;
                        }
                        m.side_tab = tab;
                        if tab == SideTab::Recent {
                            m.request(Request::LoadHome);
                        }
                        cx.notify();
                    })
                }));
                (name.into(), pick)
            })
            .collect();
        div().flex_1().p(px(4.)).rounded_full().bg(theme::card()).child(super::pills::pills("side-tabs", items, at, 0., false, Some(super::shell::SIDE_W - 84.), window))
    }

    fn fold_button(&self, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let current = self.model.read(cx).side_tab;
        let id = if open { "side-fold" } else { "side-unfold" };
        super::library::folder(
            super::library::icon_button(id, "panel").on_click(cx.listener(move |this, _, _, cx| {
                this.model.update(cx, |m, cx| {
                    if open {
                        m.close_side();
                    } else {
                        m.show_side(current);
                    }
                    cx.notify();
                })
            })),
            FOLD_TOP,
        )
    }

    fn art_morph(&self, open: bool, morphing: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cover = self.model.update(cx, |m, _| {
            let url = m.playback.item.as_ref().and_then(|i| i.cover("large")).map(str::to_owned);
            url.and_then(|u| m.cover(Some(&u)))
        })?;
        let from_right = super::shell::SIDE_W - 16. - ART;
        let rail_right = (RAIL_W - RAIL_ART) / 2.;
        Some(
            div()
                .absolute()
                .top_0()
                .right_0()
                .with_spring("side-art", gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(px(if open { 1. } else { 0. })), move |el, t| {
                    let t = unpx(t);
                    let lerp = |a: f32, b: f32| a + (b - a) * t;
                    let size = lerp(RAIL_ART, ART);
                    el.child(
                        div()
                            .absolute()
                            .top(px(lerp(RAIL_ART_TOP, ART_TOP)))
                            .right(px(lerp(rail_right, from_right)))
                            .when(!morphing, |d| d.opacity(0.))
                            .child(art(Some(cover), px(size), px(lerp(6., 16.)))),
                    )
                })
                .into_any_element(),
        )
    }

    fn rail(&self, morphing: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.model.read(cx).side_tab;
        let cover = self.model.update(cx, |m, _| {
            let url = m.playback.item.as_ref().and_then(|i| i.cover("small")).map(str::to_owned);
            url.and_then(|u| m.cover(Some(&u)))
        });
        let body = div()
            .w(px(RAIL_W))
            .h_full()
            .pt(px(FOLD_TOP))
            .pb(px(12.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(div().size(px(36.)).flex_none())
            .child(div().w(px(32.)).h(px(1.)).flex_none().bg(gpui::rgba(0xffffff1f)))
            .children(TABS.iter().enumerate().map(|(i, &(tab, _))| {
                let name = match tab {
                    SideTab::Playing => "play",
                    SideTab::Queue => "queue",
                    SideTab::Recent => "recent",
                };
                let on = tab == current;
                let button = match (tab, cover.clone()) {
                    (SideTab::Playing, Some(c)) => div()
                        .id(name)
                        .size(px(36.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(theme::selected()))
                        .hover(|s| s.bg(theme::raised()))
                        .child(div().when(morphing, |d| d.opacity(0.)).child(art(Some(c), px(RAIL_ART), px(6.)))),
                    _ => rail_button(name, name, on),
                };
                let button = button.on_click(cx.listener(move |this, _, _, cx| {
                    this.model.update(cx, |m, cx| {
                        m.show_side(tab);
                        if tab == SideTab::Recent {
                            m.request(Request::LoadHome);
                        }
                        cx.notify();
                    })
                }));
                super::menu::stagger(button, ("side-rail-st", i), i)
            }));
        let overlays = [Some(self.fold_button(false, cx)), self.art_morph(false, morphing, cx)].into_iter().flatten().collect();
        side_frame("side-w", RAIL_W, super::menu::slide(body, "side-rail-in", -8., 0.), overlays)
    }

    fn crate_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let search = rail_button("crate-rail-search", "search", false).on_click(cx.listener(|this, _, window, cx| {
            this.model.update(cx, |m, cx| {
                m.side_open = true;
                cx.notify();
            });
            window.focus(&this.records.search.read(cx).focus_handle(cx), cx);
        }));
        let body = div()
            .w(px(RAIL_W))
            .h_full()
            .pt(px(FOLD_TOP + 36. + 8.))
            .flex()
            .flex_col()
            .items_center()
            .child(search);
        side_frame("side-w", RAIL_W, super::menu::slide(body, "crate-rail-in", -8., 0.), vec![self.fold_button(false, cx)])
    }

    fn open_frame(&self, panel: gpui::Div, morphing: bool, cx: &mut Context<Self>) -> AnyElement {
        let art = if self.at_crate(cx) { None } else { self.art_morph(true, morphing, cx) };
        let overlays = [Some(self.fold_button(true, cx)), art].into_iter().flatten().collect();
        div()
            .h_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(side_frame("side-w", super::shell::SIDE_W, panel, overlays)))
            .child(self.devices(cx))
            .child(self.effects_sheet(cx))
            .child(super::player_bar::follow_mouse(cx, Self::drag_controls))
            .into_any_element()
    }

    fn remove_held(&mut self, row: usize, cx: &mut Context<Self>) {
        let slot = self.held_gone.slot(row);
        let item = self.model.read(cx).held.items().get(row).cloned();
        if let (Some(item), Some(&height)) = (item, self.held_rows.borrow().get(slot)) {
            self.held_gone.add(slot, item, height);
        }
        self.model.update(cx, |m, cx| {
            m.held.remove(row);
            cx.notify();
        });
    }

    fn rows(&self, title: String, rows: Vec<Row>, cx: &mut Context<Self>) -> AnyElement {
        let first_held = rows.iter().position(|r| matches!(r.tap, Tap::Held(_) | Tap::Gone(_)));
        let heights = self.held_rows.clone();
        div()
            .when_some(first_held, |d, first| {
                d.on_children_prepainted(move |children, _, _| {
                    *heights.borrow_mut() = children[first + 1..].iter().map(|b| b.size.height).collect();
                })
            })
            .flex()
            .flex_col()
            .child(div().pt(px(8.)).pb(px(4.)).child(label(title, 13., FontWeight::BOLD, theme::text())))
            .children(rows.into_iter().enumerate().map(|(i, r)| {
                let (uri, tap) = (r.uri, r.tap);
                let name: gpui::SharedString = r.title.clone().into();
                let row = div()
                    .id(gpui::ElementId::Name(format!("side-{uri}-{i}").into()))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .py(px(6.))
                    .px(px(6.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |m, cx| {
                            match tap {
                                Tap::Play => m.play_in(None, vec![uri.clone()], uri.clone()),
                                Tap::Skip(n) => m.skip_to(n),
                                Tap::Held(n) => m.jump_held(n),
                                Tap::Gone(_) => {}
                            }
                            cx.notify();
                        });
                    }))
                    .when_some(if let Tap::Held(n) = tap { Some(n) } else { None }, |d, n| {
                        d.on_drag(HeldDrag { index: n, name: name.clone() }, |drag, _, _, cx| cx.new(|_| DragGhost(drag.name.clone())))
                            .drag_over::<HeldDrag>(|s, _, _, _| s.bg(theme::raised()))
                            .on_drop(cx.listener(move |this, drag: &HeldDrag, _, cx| {
                                this.model.update(cx, |m, cx| {
                                    m.held.move_item(drag.index, n);
                                    cx.notify();
                                });
                            }))
                    })
                    .child(art(r.image, px(40.), px(10.)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(2.))
                            .min_w_0()
                            .child(label(r.title, 14., FontWeight::SEMIBOLD, theme::text()))
                            .child(label(r.artist, 12., FontWeight::NORMAL, theme::text_2())),
                    )
                    .when_some(if let Tap::Held(n) = tap { Some(n) } else { None }, |d, n| {
                        d.child(
                            div()
                                .id(("held-remove", n))
                                .flex_none()
                                .p(px(6.))
                                .rounded(px(8.))
                                .hover(|s| s.bg(theme::panel()))
                                .child(icon("close", 14., theme::text_2()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.remove_held(n, cx);
                                })),
                        )
                    });
                match tap {
                    Tap::Gone(slot) => self.held_gone.at(slot).map_or(div(), |l| l.fold(row, px(0.))).into_any_element(),
                    _ => row.into_any_element(),
                }
            }))
            .into_any_element()
    }

    fn queue_sections(&self, limit: Option<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sections: Vec<(String, Vec<Row>)> = self.model.update(cx, |m, _| {
            let context = m.context_name();
            let upcoming = m.playback.upcoming.clone();
            let mut held: Vec<(Held, Tap)> = m.held.items().iter().cloned().enumerate().map(|(i, h)| (h, Tap::Held(i))).collect();
            for l in self.held_gone.iter() {
                held.insert(l.at.min(held.len()), (l.item.clone(), Tap::Gone(l.at)));
            }
            let held: Vec<Row> = held
                .into_iter()
                .map(|(h, tap)| Row { image: m.cover(h.cover.as_deref()), title: h.name, artist: h.artists, uri: h.uri, tap })
                .collect();
            let mut held = Some(held);
            let mut flat: Vec<(String, Row)> = Vec::new();
            for (title, list) in group_queue(&upcoming) {
                if title != QUEUED
                    && let Some(rows) = held.take()
                {
                    flat.extend(rows.into_iter().map(|r| (QUEUED.to_owned(), r)));
                }
                let name = match (title, &context) {
                    ("Next from", Some(c)) => format!("Next from: {c}"),
                    (t, _) => t.to_owned(),
                };
                for q in list {
                    let small = q.item.cover("small").map(str::to_owned);
                    let tap = Tap::Skip(upcoming.iter().position(|e| std::ptr::eq(e, q)).unwrap_or(0));
                    flat.push((name.clone(), Row { image: m.cover(small.as_deref()), title: q.item.name().to_owned(), artist: q.item.artists(), uri: q.item.uri.clone(), tap }));
                }
                if title == QUEUED
                    && let Some(rows) = held.take()
                {
                    flat.extend(rows.into_iter().map(|r| (QUEUED.to_owned(), r)));
                }
            }
            if let Some(rows) = held.take() {
                flat.extend(rows.into_iter().map(|r| (QUEUED.to_owned(), r)));
            }
            flat.truncate(limit.unwrap_or(usize::MAX));
            let mut sections: Vec<(String, Vec<Row>)> = Vec::new();
            for (title, row) in flat {
                match sections.last_mut() {
                    Some((t, rows)) if *t == title => rows.push(row),
                    _ => sections.push((title, vec![row])),
                }
            }
            sections
        });
        sections.into_iter().map(|(t, rows)| self.rows(t, rows, cx)).collect()
    }

    fn devices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let m = self.model.read(cx);
        let (open, devices, playback) = (m.devices_open, m.devices.clone(), m.playback.clone());
        let full = devices_visible(m);
        let body = div()
            .w_full()
            .p(px(DEV_PAD))
            .pb(px(DEV_PAD + super::library::RISE_JOIN))
            .bg(theme::bar())
            .flex()
            .flex_col()
            .child(
                div().h(px(DEV_HEAD)).flex().items_center().justify_between().child(label("Devices".to_owned(), 13., FontWeight::BOLD, theme::text())).child(
                    rail_button("devices-close", "close", false).on_click(cx.listener(|this, _, _, cx| {
                        this.model.update(cx, |m, cx| {
                            m.close_devices();
                            cx.notify();
                        })
                    })),
                ),
            )
            .children(devices.into_iter().enumerate().map(|(i, d)| {
                let target = d.id.clone();
                let name = if playback.is_this_device(&d.name) { "This computer".to_owned() } else { d.name.clone() };
                div()
                    .id(("device", i))
                    .h(px(DEV_ROW))
                    .px(px(6.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(super::icon("devices", 18., if d.active { theme::accent() } else { theme::text_2() }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(label(name, 14., FontWeight::SEMIBOLD, if d.active { theme::accent() } else { theme::text() }))
                            .child(label(d.kind.clone(), 12., FontWeight::NORMAL, theme::text_2())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |m, cx| {
                            m.request(Request::Transfer(target.clone()));
                            m.close_devices();
                            cx.notify();
                        })
                    }))
            }))
            .when(m.devices.is_empty(), |d| {
                let text = m.devices_error.clone().unwrap_or_else(|| "No other devices found. Open Spotify on another device on your network.".to_owned());
                d.child(div().h(px(DEV_ROW)).flex().flex_col().justify_center().child(label(
                    text,
                    13.,
                    FontWeight::NORMAL,
                    theme::text_2(),
                )))
            })
            .when(open, |d| {
                d.on_mouse_down_out(cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.model.update(cx, |m, cx| {
                        m.close_devices();
                        m.dismiss_at(e.position);
                        cx.notify();
                    })
                }))
            });
        let jam_h = self.model.read(cx).jam_h.clone();
        let body = body.children(super::jam::section(&self.model, jam_h, cx));
        super::library::rising("side-devices-h", open, full, body)
    }

    fn recent(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows: Vec<Row> = self.model.update(cx, |m, _| {
            let list = m.home.as_ref().map(|h| h.recent.clone()).unwrap_or_default();
            list.into_iter()
                .map(|r| Row { image: m.cover(r.track.cover.as_deref()), title: r.track.name.clone(), artist: r.track.artist_line(), uri: r.track.uri, tap: Tap::Play })
                .collect()
        });
        if rows.is_empty() {
            return Vec::new();
        }
        vec![self.rows("Recently played".into(), rows, cx)]
    }
}

impl Render for Side {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.model.read(cx).side_open;
        if open != self.was_open {
            self.was_open = open;
            self.moved = Some(std::time::Instant::now());
            self.came_from = 16.;
        }
        self.held_gone.take_done();
        if self.held_gone.len() > 0 {
            window.request_animation_frame();
        }
        let tab_now = self.model.read(cx).side_tab;
        if tab_now != self.last_tab {
            let at = |t: SideTab| TABS.iter().position(|(x, _)| *x == t).unwrap_or(0) as f32;
            self.came_from = 16. * (at(tab_now) - at(self.last_tab)).signum();
            self.last_tab = tab_now;
        }
        let morphing = self.moved.is_some_and(|t| t.elapsed().as_millis() < MORPH_MS);
        if morphing {
            window.request_animation_frame();
        }
        let booth = self.at_crate(cx);
        let morphing = morphing && tab_now == SideTab::Playing && !booth;
        if !open {
            return if booth { self.crate_rail(cx).into_any_element() } else { self.rail(morphing, cx).into_any_element() };
        }
        if booth {
            let panel = self.crate_panel(window, cx);
            return self.open_frame(panel, false, cx);
        }
        let has_item = self.model.read(cx).playback.item.is_some();
        let tab = self.model.read(cx).side_tab;
        let body: Vec<AnyElement> = match tab {
            SideTab::Playing => {
                let mut out = Vec::new();
                if has_item {
                    let cover = self.model.update(cx, |m, _| {
                        let url = m.playback.item.as_ref().and_then(|i| i.cover("large")).map(str::to_owned);
                        m.cover(url.as_deref())
                    });
                    let (title, artists) = {
                        let item = self.model.read(cx).playback.item.clone().unwrap_or_default();
                        (item.name().to_owned(), item.artists())
                    };
                    out.push(
                        div()
                            .pt(px(4.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().when(morphing, |d| d.opacity(0.)).child(art(cover, px(ART), px(16.))))
                            .child(div().pt(px(8.)).child(super::label(title, 20., FontWeight::BOLD, theme::text())))
                            .child(super::label(artists, 14., FontWeight::NORMAL, theme::text_2()))
                            .into_any_element(),
                    );
                }
                out.extend(self.queue_sections(Some(4), cx));
                out
            }
            SideTab::Queue => {
                let mut out = self.queue_sections(None, cx);
                if out.is_empty() {
                    let text = label("There is nothing in the queue", 14., FontWeight::NORMAL, theme::text_2());
                    out.push(div().pt(px(32.)).flex().justify_center().child(text).into_any_element());
                }
                out
            }
            SideTab::Recent => self.recent(cx),
        };
        let panel = div()
            .w(px(super::shell::SIDE_W))
            .h_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div().w_full().flex().items_center().gap(px(8.)).child(self.tabs(window, cx)).child(div().size(px(36.)).flex_none()),
            )
            .child(super::menu::slide(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("side-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .children(body),
                    )
                    .child(super::library::rims(10., 0., 0., theme::panel())),
                ("side-in", tab as usize),
                self.came_from,
                0.,
            ));
        self.open_frame(panel, morphing, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Entity as Item;

    fn q(source: &str, uri: &str) -> QueueEntry {
        QueueEntry { uid: String::new(), source: source.into(), item: Item { uri: uri.into(), ..Default::default() } }
    }

    #[test]
    fn queue_groups_keep_first_seen_order() {
        let list = [q("queue", "a"), q("context", "b"), q("queue", "c"), q("autoplay", "d"), q("context", "e")];
        let g = group_queue(&list);
        let shape: Vec<_> = g.iter().map(|(t, l)| (*t, l.iter().map(|e| e.item.uri.as_str()).collect::<Vec<_>>())).collect();
        assert_eq!(shape, vec![("Next in queue", vec!["a", "c"]), ("Next from", vec!["b", "e"]), ("Next up", vec!["d"])]);
    }
}
