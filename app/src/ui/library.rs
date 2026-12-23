use std::sync::Arc;

use gpui::{
    AnimationExt, AnyElement, Context, ElementId, Focusable, FontWeight, Image, IntoElement, MouseButton, ParentElement, SharedString, Styled, Window,
    div, prelude::*,
};

use super::menu::Target;
use super::shell::{LIB_W, LibFilter, LibSort, Shell};
use super::{art, icon, label, theme};
use super::zoom::{px, unpx};
use crate::nav::Route;
use crate::web_api::library::Card;

pub(super) fn row(
    id: impl Into<ElementId>,
    selected: bool,
    cover: AnyElement,
    name: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    let subtitle: SharedString = subtitle.into();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(12.))
        .p(px(8.))
        .rounded(px(12.))
        .cursor_pointer()
        .when(selected, |d| d.bg(theme::selected()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::raised())))
        .child(cover)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .child(label(name.into(), 14., FontWeight::SEMIBOLD, theme::text()))
                .when(!subtitle.is_empty(), |d| d.child(label(subtitle, 12., FontWeight::NORMAL, theme::text_2()))),
        )
}

pub(super) fn lib_view(list: Vec<Card>, sort: LibSort, query: &str, pins: &[String]) -> Vec<Card> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<Card> = list
        .into_iter()
        .filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q) || c.subtitle.to_lowercase().contains(&q))
        .collect();
    match sort {
        LibSort::Recents => {}
        LibSort::Alphabetical => out.sort_by_key(|c| c.name.to_lowercase()),
        LibSort::Creator => out.sort_by_key(|c| (c.subtitle.to_lowercase(), c.name.to_lowercase())),
    }
    out.sort_by_key(|c| !pins.contains(&c.uri));
    out
}

fn row_spans(rows: &[gpui::Bounds<gpui::Pixels>]) -> Vec<(gpui::Pixels, gpui::Pixels)> {
    rows.iter().map(|b| (b.top() - rows[0].top(), b.size.height)).collect()
}

fn tile(name: &str, size: f32, bg: gpui::Rgba, color: gpui::Rgba) -> AnyElement {
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(10.))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(name, 20., color))
        .into_any_element()
}

impl Shell {
    pub(super) fn library_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.model.read(cx).history.current().clone();
        let filter = self.lib_filter;
        let (sort, query) = (self.lib_sort, self.lib_search.read(cx).text().to_owned());
        let rows: Vec<_> = self.model.update(cx, |m, _| {
            let Some(lib) = m.library.clone() else { return Vec::new() };
            let list = match filter {
                LibFilter::Playlists => lib.playlists,
                LibFilter::Albums => lib.albums,
                LibFilter::Artists => lib.artists,
                LibFilter::Podcasts => lib.shows,
                LibFilter::Audiobooks => lib.audiobooks,
            };
            lib_view(list, sort, &query, &m.prefs.pins)
                .into_iter()
                .map(|c| {
                    let route = Route::from_uri(&c.uri);
                    let cover = m.cover(c.thumb.as_deref());
                    let pinned = m.prefs.pinned(&c.uri);
                    (route, c, cover, pinned)
                })
                .collect()
        });
        let signed_in = self.model.read(cx).signed_in();
        let grid = self.model.read(cx).prefs.lib_grid;

        let header = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(40.))

            .child(self.filter_picker(window, cx))
            .child(div().flex_1())
            .when(signed_in, |d| {
                d.child(
                    icon_button("lib-create", "plus").on_click(cx.listener(|this, _, _, cx| {
                        this.model.update(cx, |m, cx| {
                            m.create_playlist(Vec::new());
                            cx.notify();
                        });
                    })),
                )
            })
            .child(div().size(px(36.)).flex_none());
        let fold = icon_button("lib-collapse", "panel").on_click(cx.listener(|this, _, _, cx| {
            this.lib_open = false;
            this.model.update(cx, |m, _| m.add_open = false);
            cx.notify();
        }));
        let liked = signed_in.then(|| {
            row("lib-liked", false, tile("heart-fill", 48., theme::accent(), theme::on_accent()), "Liked Songs", "Playlist")
                .on_click(cx.listener(|this, _, _, cx| this.go(Route::Liked, cx)))
        });

        self.lib_gone.take_done();
        let offset = usize::from(liked.is_some());
        let picked = if current == Route::Liked && liked.is_some() {
            Some(0)
        } else {
            rows.iter().position(|(r, ..)| r.as_ref() == Some(&current)).map(|i| self.lib_gone.slot(i) + offset)
        };
        if grid {
            self.lib_rows.borrow_mut().clear();
            self.lib_gone.clear();
        }
        let span = picked.and_then(|at| self.lib_rows.borrow().get(at).copied());
        let glider = span.map(|(top, height)| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(height)
                .rounded(px(12.))
                .bg(theme::selected())
                .with_spring("lib-glide", gpui::SpringAnimation::new(PANEL_SPRING).to(top), |el, y| el.top(y))
        });
        let (spans, first_row) = (self.lib_rows.clone(), usize::from(glider.is_some()));
        let mut items: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(i, (route, c, cover, pinned))| {
                let selected = route.as_ref().is_some_and(|r| *r == current);
                let menu_card = c.clone();
                let uri = c.uri.clone();
                if !grid && self.confirm_row.as_deref() == Some(c.uri.as_str()) {
                    let el = self.confirm_delete(i, c, cover, cx);
                    return super::menu::reveal(el, ("lib-del", i), 0.).into_any_element();
                }
                let el = if grid {
                    div()
                        .id(("lib", i))
                        .w(px(90.))
                        .p(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(theme::selected()))
                        .when(!selected, |d| d.hover(|s| s.bg(theme::raised())))
                        .child(self.hero(c.uri.clone(), super::hero::Rank::Row, cover, 82., if c.round { 41. } else { 8. }))
                        .child(label(c.name, 12., FontWeight::SEMIBOLD, theme::text()))
                } else {
                    row(("lib", i), false, self.hero(c.uri.clone(), super::hero::Rank::Row, cover, 48., if c.round { 24. } else { 10. }), c.name, c.subtitle)
                        .when(pinned, |d| d.child(div().ml_auto().flex_none().child(icon("pin", 14., theme::accent()))))
                };
                el
                    .on_click(cx.listener(move |this, _, _, cx| match &route {
                        Some(r) => this.go(r.clone(), cx),
                        None => this.play(Some(uri.clone()), Vec::new(), String::new(), cx),
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            this.open_menu(e.position, Target::Card(menu_card.clone()), cx)
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        for (slot, (c, cover)) in self.lib_gone.iter().map(|l| (l.at, l.item.clone())).collect::<Vec<_>>() {
            let row = self.confirm_delete(usize::MAX - slot, c, cover, cx);
            if let Some(l) = self.lib_gone.at(slot) {
                items.insert(slot.min(items.len()), l.fold(row, px(2.)).into_any_element());
            }
            window.request_animation_frame();
        }
        let list = div()
            .when(!grid, |d| {
                d.on_children_prepainted(move |children, window, _| {
                    let now = row_spans(&children[first_row..]);
                    if *spans.borrow() != now {
                        *spans.borrow_mut() = now;
                        window.request_animation_frame();
                    }
                })
            })
            .id("lib-list")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(glider)
            .flex()
            .when(grid, |d| d.flex_wrap().gap(px(4.)).content_start())
            .when(!grid, |d| d.flex_col().gap(px(2.)))
            .when(!grid, |d| d.children(liked))
            .children(items);

        let search_focus = self.lib_search.read(cx).focus_handle(cx);
        let focused = search_focus.is_focused(window);
        let open = focused || !query.is_empty();
        let tools = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .id("lib-search")
                    .when(open, |d| d.flex_1().min_w_0().px(px(10.)).bg(theme::raised()))
                    .when(!open, |d| d.w(px(32.)).justify_center().hover(|s| s.bg(theme::raised())))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .overflow_hidden()
                    .rounded_full()
                    .cursor_pointer()
                    .when(focused, |d| d.border_1().border_color(theme::text()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&search_focus, cx))
                    .child(icon("search", 16., theme::text_2()))
                    .when(open, |d| d.child(div().flex_1().min_w_0().child(self.lib_search.clone()))),
            )
            .when(!open, |d| d.child(div().flex_1()))
            .child(
                div()
                    .id("lib-sort")
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .text_size(px(13.))
                    .text_color(theme::text_2())
                    .child(sort.name())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.lib_sort = this.lib_sort.next();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("lib-layout")
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(icon(if grid { "list" } else { "grid" }, 16., theme::text_2()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.model.update(cx, |m, cx| {
                            m.prefs.lib_grid = !m.prefs.lib_grid;
                            m.prefs.save();
                            cx.notify();
                        });
                    })),
            );

        let body = div()
            .w(px(LIB_W))
            .h_full()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(header)
            .when(signed_in, |d| {
                d.child(tools).child(
                    div().relative().flex_1().min_h_0().flex().flex_col().child(super::menu::reveal(list, ("lib-view", grid as usize), 0.)).child(rims(12., 0., 0., theme::panel())),
                )
            });
        side_frame("lib-w", LIB_W, super::menu::slide(body, "lib-in", -16., 0.), vec![folder(fold, LIB_FOLD_TOP)])
    }

    fn confirm_delete(&mut self, i: usize, c: Card, cover: Option<Arc<Image>>, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let radius = if c.round { 24. } else { 10. };
        let gone = (c.clone(), cover.clone());
        div()
            .id(("lib", i))
            .flex()
            .items_center()
            .gap(px(10.))
            .p(px(8.))
            .rounded(px(12.))
            .bg(gpui::rgba(0xc42b1c2e))
            .border_1()
            .border_color(gpui::rgba(0xc42b1c88))
            .child(art(cover, px(48.), px(radius)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(label(format!("Delete {}?", c.name), 14., FontWeight::SEMIBOLD, theme::text()))
                    .child(label("It leaves your library", 12., FontWeight::NORMAL, theme::text_2())),
            )
            .child(super::dialog::button("lib-del-keep", "Keep", false).h(px(32.)).px(px(12.)).text_size(px(13.)).on_click(
                cx.listener(|this, _, _, cx| {
                    this.confirm_row = None;
                    cx.notify();
                }),
            ))
            .child(
                super::dialog::button("lib-del-go", "Delete", true)
                    .h(px(32.))
                    .px(px(12.))
                    .text_size(px(13.))
                    .bg(theme::danger())
                    .text_color(theme::text())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_row = None;
                        this.leave_library(i, gone.clone());
                        this.model.update(cx, |m, cx| {
                            m.delete_playlist(&gone.0.uri);
                            cx.notify();
                        });
                    })),
            )
    }

    fn leave_library(&mut self, row: usize, gone: (Card, Option<Arc<Image>>)) {
        let slot = self.lib_gone.slot(row);
        if let Some(&(_, height)) = self.lib_rows.borrow().get(slot + 1) {
            self.lib_gone.add(slot, gone, height);
        }
    }

    fn filter_picker(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.lib_filter;
        let open = self.lib_pick.open;
        let tab_w = super::pills::text_w(&current.name().into(), 16., FontWeight::BOLD, window) + 12. + 6. + 14. + 10.;
        let head = |id: &'static str, up: bool| {
            div()
                .id(id)
                .h(px(PICK_H))
                .pl(px(12.))
                .pr(px(10.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .child(label(current.name(), 16., FontWeight::BOLD, theme::text()))
                .child(icon(if up { "chevron-up" } else { "chevron-down" }, 14., theme::text_2()))
        };
        div()
            .relative()
            .child(head("lib-filter", false).w(px(tab_w)).rounded_full().hover(|s| s.bg(theme::raised())).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.lib_pick.press();
                    cx.notify();
                }),
            ))
            .child({
                let list_h = 4. + LibFilter::ALL.len() as f32 * PICK_ROW + 6.;
                let list_w = PICK_W.max(tab_w + PICK_R);
                let list = div()
                    .px(px(4.))
                    .flex()
                    .flex_col()
                    .children(LibFilter::ALL.into_iter().map(|f| {
                        div()
                            .id(f.name())
                            .w(px(list_w - 8.))
                            .h(px(PICK_ROW))
                            .px(px(8.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .rounded(px(12.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::selected()))
                            .child(label(f.name(), 14., FontWeight::SEMIBOLD, if f == current { theme::accent() } else { theme::text() }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.lib_filter = f;
                                this.lib_pick.open = false;
                                cx.notify();
                            }))
                    }));
                let head = head("lib-filter-open", open).w(px(tab_w)).flex_none();
                let head = if open {
                    head.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.lib_pick.open = false;
                            cx.notify();
                        }),
                    )
                } else {
                    head
                };
                let live = open || window.is_window_active();
                let size = Joined { head_w: tab_w, head_h: PICK_H, list_w, list_h };
                joined("lib-pick", size, open, live, theme::panel(), head, list, cx.listener(|this, _, _, cx| {
                    this.lib_pick.dismiss();
                    cx.notify();
                }))
            })
    }

    pub(super) fn library_rail(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.model.read(cx).history.current().clone();
        let signed_in = self.model.read(cx).signed_in();
        let items: Vec<_> = self.model.update(cx, |m, _| {
            let Some(lib) = m.library.clone() else { return Vec::new() };
            lib_view(lib.playlists, LibSort::Recents, "", &m.prefs.pins)
                .into_iter()
                .filter_map(|c| Some((Route::from_uri(&c.uri)?, m.cover(c.thumb.as_deref()), c.round)))
                .collect()
        });
        let body = div()
            .id("lib-rail")
            .w(px(RAIL_W))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .overflow_y_scroll()
            .when(signed_in, |d| {
                d.child(super::menu::stagger(
                    div()
                        .id("rail-liked")
                        .p(px(2.))
                        .rounded(px(12.))
                        .cursor_pointer()
                        .when(current == Route::Liked, |d| d.bg(theme::selected()))
                        .child(tile("heart-fill", 44., theme::accent(), theme::on_accent()))
                        .on_click(cx.listener(|this, _, _, cx| this.go(Route::Liked, cx))),
                    "rail-st-liked",
                    0,
                ))
            })
            .children(items.into_iter().enumerate().map(|(i, (route, cover, round))| {
                let on = route == current;
                let el = div()
                    .id(("rail", i))
                    .p(px(2.))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::selected()))
                    .child(match super::hero::key_of(&route) {
                        Some(key) => self.hero(key, super::hero::Rank::Rail, cover, 44., if round { 22. } else { 10. }),
                        None => art(cover, px(44.), if round { px(22.) } else { px(10.) }),
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.go(route.clone(), cx)));
                super::menu::stagger(el, ("rail-st", i), i + 1)
            }));
        let fold = icon_button("rail-open", "panel").on_click(cx.listener(|this, _, _, cx| {
            this.lib_open = true;
            cx.notify();
        }));
        let body = div()
            .w(px(RAIL_W))
            .h_full()
            .pt(px(LIB_FOLD_TOP))
            .pb(px(12.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(div().size(px(36.)).flex_none())
            .child(div().w(px(32.)).h(px(1.)).flex_none().bg(gpui::rgba(0xffffff1f)))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(body.flex_1().min_h_0())
                    .child(rims(RAIL_ART_R, RAIL_ART_X, 0., theme::panel())),
            );
        side_frame("lib-w", RAIL_W, super::menu::slide(body, "lib-rail-in", 8., 0.), vec![folder(fold, LIB_FOLD_TOP)])
    }
}

pub(super) const RAIL_W: f32 = 64.;
const RAIL_ART_R: f32 = 10.;
const RAIL_ART_X: f32 = (RAIL_W - 44.) / 2.;

pub(super) fn rims(r: f32, x: f32, y: f32, fill: gpui::Rgba) -> impl IntoElement {
    div().absolute().left_0().right_0().top(px(y)).bottom(px(y)).child(
        gpui::canvas(|_, _, _| (), move |b, _, window, _| {
            let (w, h) = (unpx(b.size.width), unpx(b.size.height));
            for (cx, dx) in [(x, 1.), (w - x, -1.)] {
                for (cy, dy) in [(0., 1.), (h, -1.)] {
                    let at = |u: f32, v: f32| gpui::point(b.origin.x + px(cx + u * dx), b.origin.y + px(cy + v * dy));
                    let mut p = gpui::PathBuilder::fill();
                    p.move_to(at(0., 0.));
                    p.line_to(at(r, 0.));
                    p.arc_to(gpui::point(px(r), px(r)), px(0.), false, (dx > 0.) != (dy > 0.), at(0., r));
                    p.close();
                    if let Ok(path) = p.build() {
                        window.paint_path(path, fill);
                    }
                }
            }
        })
        .size_full(),
    )
}

pub(super) struct Joined {
    pub head_w: f32,
    pub head_h: f32,
    pub list_w: f32,
    pub list_h: f32,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn joined(
    id: &'static str,
    size: Joined,
    open: bool,
    live: bool,
    behind: gpui::Rgba,
    head: gpui::Stateful<gpui::Div>,
    list: gpui::Div,
    on_out: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let Joined { head_w, head_h, list_w, list_h } = size;
    let shape = div().relative().w(px(list_w));
    let shape = if open { shape.occlude().on_mouse_down_out(on_out) } else { shape };
    let pill = head_h / 2.;
    let shape = shape.with_spring(id, gpui::SpringAnimation::new(PANEL_SPRING).to(px(if open { list_h } else { 0. })), move |el, p| {
        let p = if live { unpx(p).max(0.) } else { 0. };
        let k = (p / PICK_R).min(1.);
        let extra = (list_w - head_w) * (p / list_h).min(1.);
        let o = head_h * (1. - k);
        let bottom = pill + (16. - pill) * k;
        let f = (PICK_R * k).min(extra);
        let fill = if open { theme::raised() } else { theme::raised().opacity(k) };
        let fillet = div()
            .absolute()
            .left(px(head_w))
            .top(px(head_h - f))
            .size(px(f))
            .bg(theme::raised())
            .child(div().size_full().rounded_bl(px(f)).bg(behind));
        el.h(px(head_h + p))
            .when(p < 0.5 && !open, |el| el.opacity(0.))
            .child(fillet)
            .child(
                list.absolute()
                    .left_0()
                    .overflow_hidden()
                    .top(px(head_h - o))
                    .pt(px(4. + o))
                    .w(px(head_w + extra))
                    .h(px(p + o))
                    .bg(fill)
                    .rounded_tl(px(pill * (1. - k)))
                    .rounded_tr(px((pill * (1. - k)).max(16f32.min(extra))))
                    .rounded_b(px(bottom)),
            )
            .child(head.w(px(head_w)).flex_none().rounded_t(px(pill + (16. - pill) * k)).rounded_b(px(pill * (1. - k))).bg(fill))
    });
    div().absolute().top_0().left_0().child(gpui::deferred(gpui::anchored().snap_to_window().child(shape)).with_priority(1))
}

const PICK_H: f32 = 34.;
const PICK_ROW: f32 = 36.;
const PICK_W: f32 = 200.;
const PICK_R: f32 = 12.;
pub(super) const PANEL_SPRING: gpui::SpringConfig = gpui::SpringConfig::new(273.0, 28.4, 1.0);

pub(super) fn spring_w(el: gpui::Div, id: &'static str, width: f32) -> impl IntoElement {
    el.with_spring(id, gpui::SpringAnimation::new(PANEL_SPRING).to(px(width)), |el, w| el.w(w))
}

pub(super) const RISE_JOIN: f32 = 20.;
pub(super) const CARD_R: f32 = 20.;
pub(super) const JOIN_R: f32 = CARD_R + super::shell::GAP;

pub(super) struct Neck {
    pub foot: f32,
    pub radius: f32,
    pub tangent: (f32, f32),
}

pub(super) fn neck(visible: f32) -> Option<Neck> {
    if visible <= 0. {
        return None;
    }
    let r = CARD_R;
    let s = JOIN_R * (visible / (r + JOIN_R)).min(1.);
    let centre = visible - r;
    if centre >= s {
        return Some(Neck { foot: s, radius: s, tangent: (0., s) });
    }
    let foot = ((r + s).powi(2) - (s - centre).powi(2)).sqrt() - r;
    let k = r / (r + s);
    Some(Neck { foot, radius: s, tangent: (-r + k * (foot + r), centre + k * (s - centre)) })
}

pub(super) fn rising(id: &'static str, open: bool, full: f32, body: gpui::Div) -> impl IntoElement {
    let gap = super::shell::GAP;
    let target = px(if open { full } else { 0. });
    div()
        .flex_none()
        .w_0()
        .min_w_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(body.mt(px(gap)).flex_1().min_h(px(full + RISE_JOIN)).rounded_t(px(CARD_R)))
        .with_spring(id, gpui::SpringAnimation::new(PANEL_SPRING).to(target), move |el, h| {
            let h = unpx(h).max(0.);
            let e = h.min(RISE_JOIN);
            el.h(px(h + gap + e)).mb(px(-(gap + e)))
        })
}

const LIB_FOLD_TOP: f32 = 10.;

pub(super) fn side_frame(id: &'static str, width: f32, body: impl IntoElement, overlays: Vec<AnyElement>) -> impl IntoElement {
    spring_w(div().relative().flex_none().h_full().overflow_hidden().rounded(px(20.)).bg(theme::panel()).child(body).children(overlays), id, width)
}

pub(super) fn folder(button: gpui::Stateful<gpui::Div>, top: f32) -> AnyElement {
    button.absolute().top(px(top)).right(px((RAIL_W - 36.) / 2.)).into_any_element()
}

pub(super) fn icon_button(id: &'static str, name: &'static str) -> gpui::Stateful<gpui::Div> {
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
        .child(icon(name, 18., theme::text_2()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, subtitle: &str) -> Card {
        Card { name: name.into(), subtitle: subtitle.into(), ..Default::default() }
    }

    #[test]
    fn neck_stays_tangent_to_card_corner_and_bar() {
        assert!(neck(0.).is_none());
        assert!(neck(-3.).is_none());
        for v in [52., 400.] {
            let n = neck(v).unwrap();
            assert_eq!((n.foot, n.radius, n.tangent), (32., 32., (0., 32.)));
        }
        let near = neck(51.999).unwrap();
        assert!((near.foot - 32.).abs() < 0.01 && near.tangent.0.abs() < 0.01);
        let mut last = f32::MAX;
        for v in [50., 40., 30., 20., 10., 5., 1.] {
            let n = neck(v).unwrap();
            let (tu, tw) = n.tangent;
            let to_corner = ((tu + CARD_R).powi(2) + (tw - (v - CARD_R)).powi(2)).sqrt();
            let to_fillet = ((tu - n.foot).powi(2) + (tw - n.radius).powi(2)).sqrt();
            assert!((to_corner - CARD_R).abs() < 1e-3, "v {v}");
            assert!((to_fillet - n.radius).abs() < 1e-3, "v {v}");
            assert!(tw <= v + 1e-3 && n.radius < last);
            last = n.radius;
        }
    }

    #[test]
    fn highlight_follows_rows_below_a_wrapped_name() {
        let row = |y: f32, h: f32| gpui::Bounds::new(gpui::point(px(8.), px(y)), gpui::size(px(284.), px(h)));
        let spans = row_spans(&[row(100., 64.), row(166., 87.), row(255., 64.)]);
        assert_eq!(spans, [(px(0.), px(64.)), (px(66.), px(87.)), (px(155.), px(64.))]);
        assert!(row_spans(&[]).is_empty());
    }

    #[test]
    fn lib_view_filters_and_sorts() {
        let list = vec![card("beta", "Playlist · zed"), card("Alpha", "Playlist · amy"), card("gamma", "Playlist · amy")];
        let names = |v: Vec<Card>| v.into_iter().map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(names(lib_view(list.clone(), LibSort::Recents, "", &[])), ["beta", "Alpha", "gamma"]);
        assert_eq!(names(lib_view(list.clone(), LibSort::Alphabetical, "", &[])), ["Alpha", "beta", "gamma"]);
        assert_eq!(names(lib_view(list.clone(), LibSort::Creator, "", &[])), ["Alpha", "gamma", "beta"]);
        assert_eq!(names(lib_view(list.clone(), LibSort::Recents, " AMY ", &[])), ["Alpha", "gamma"]);
        let mut pinned = list;
        pinned[2].uri = "spotify:playlist:g".into();
        assert_eq!(
            names(lib_view(pinned, LibSort::Alphabetical, "", &["spotify:playlist:g".into()])),
            ["gamma", "Alpha", "beta"]
        );
    }
}
