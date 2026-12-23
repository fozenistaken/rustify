use gpui::{AnimationExt, AnyElement, Context, Focusable, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled, Window, anchored, deferred, div, prelude::*};

use super::dj_crate::SongDrag;
use super::shell::Shell;
use super::{art, icon, label, theme};
use super::zoom::{px, unpx};
use crate::nav::Route;
use crate::queue::Held;
use crate::web_api::library::{Card, Track};

const BAR_W: f32 = 420.;
const BAR_H: f32 = 40.;
const R: f32 = BAR_H / 2.;
const PAD: f32 = 8.;
const KEY_W: f32 = 46.;
const KEY_H: f32 = 20.;
const CLEAR_D: f32 = 28.;
const SLOT_RIGHT: f32 = 14.;
const SLOT_OUT: f32 = 72.;
const SLOT_ROOM: f32 = 36.;
const RECENT_H: f32 = 40.;
const RESULT_H: f32 = 52.;
const GROUP_H: f32 = 28.;
const ALL_H: f32 = 40.;
const SONGS: usize = 3;
const CARDS: usize = 2;
const ROW_GROUP: &str = "search-row";
const TOP: f32 = 48.;
const MARGIN: f32 = 12.;

#[derive(Clone)]
pub(super) enum Item {
    Recent(String),
    Track(Track),
    Card(Card),
    All(String),
}

impl Item {
    fn height(&self) -> f32 {
        match self {
            Item::Recent(_) => RECENT_H,
            Item::Track(_) | Item::Card(_) => RESULT_H,
            Item::All(_) => ALL_H,
        }
    }
}

pub(super) enum Line {
    Group(&'static str),
    Item(usize, Item),
}

pub(super) fn lines(query: &str, recent: &[String], results: Option<&crate::web_api::library::SearchResults>) -> Vec<Line> {
    let mut out = Vec::new();
    let mut n = 0;
    let mut push = |out: &mut Vec<Line>, item: Item| {
        out.push(Line::Item(n, item));
        n += 1;
    };
    if query.is_empty() {
        for q in recent {
            push(&mut out, Item::Recent(q.clone()));
        }
        return out;
    }
    if let Some(r) = results {
        if !r.tracks.is_empty() {
            out.push(Line::Group("Songs"));
            for t in r.tracks.iter().take(SONGS) {
                push(&mut out, Item::Track(t.clone()));
            }
        }
        for (title, cards) in [("Artists", &r.artists), ("Albums", &r.albums), ("Playlists", &r.playlists)] {
            if cards.is_empty() {
                continue;
            }
            out.push(Line::Group(title));
            for c in cards.iter().take(CARDS) {
                push(&mut out, Item::Card(c.clone()));
            }
        }
    }
    push(&mut out, Item::All(query.to_owned()));
    out
}

pub(super) fn height(lines: &[Line]) -> f32 {
    if lines.is_empty() {
        return 0.;
    }
    2. * PAD + lines.iter().map(|l| match l {
        Line::Group(_) => GROUP_H,
        Line::Item(_, item) => item.height(),
    }).sum::<f32>()
}

pub(super) fn step(at: Option<usize>, by: isize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let len = len as isize;
    let next = match at {
        Some(i) => i as isize + by,
        None if by > 0 => 0,
        None => len - 1,
    };
    Some(next.rem_euclid(len) as usize)
}

fn playable(cover: AnyElement, radius: gpui::Pixels) -> gpui::Div {
    div().relative().flex_none().child(cover).child(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius)
            .bg(gpui::rgba(0x00000099))
            .opacity(0.)
            .group_hover(ROW_GROUP, |s| s.opacity(1.))
            .child(icon("play", 18., theme::text())),
    )
}

impl Shell {
    fn search_lines(&self, cx: &Context<Self>) -> Vec<Line> {
        let m = self.model.read(cx);
        let query = self.search.read(cx).text().trim().to_owned();
        let results = m.search.as_ref().filter(|(q, _)| *q == query).map(|(_, r)| r);
        lines(&query, &m.prefs.recent_searches, results)
    }

    fn search_item(&self, at: usize, cx: &Context<Self>) -> Option<Item> {
        self.search_lines(cx).into_iter().find_map(|l| match l {
            Line::Item(i, item) if i == at => Some(item),
            _ => None,
        })
    }

    pub(super) fn step_search(&mut self, by: isize, cx: &mut Context<Self>) {
        let len = self.search_lines(cx).iter().filter(|l| matches!(l, Line::Item(..))).count();
        self.search_hl = step(self.search_hl, by, len);
        if let Some(at) = self.search_hl
            && let Some(row) = self.search_lines(cx).iter().position(|l| matches!(l, Line::Item(i, item) if *i == at && !matches!(item, Item::All(_))))
        {
            self.search_scroll.scroll_to_item(row);
        }
        self.search_open = true;
        cx.notify();
    }

    pub(super) fn submit_search(&mut self, q: String, cx: &mut Context<Self>) {
        match self.search_hl.and_then(|i| self.search_item(i, cx)) {
            Some(item) => self.pick_search(item, false, cx),
            None => self.on_search(q, true, cx),
        }
    }

    fn pick_search(&mut self, item: Item, play: bool, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_owned();
        self.search_hl = None;
        self.search_open = false;
        match item {
            Item::Recent(q) => {
                self.search.update(cx, |s, cx| s.set_text(&q, cx));
                self.on_search(q, true, cx);
            }
            Item::All(q) => self.on_search(q, true, cx),
            Item::Track(t) => {
                self.model.update(cx, |m, _| m.remember_search(&query));
                self.play(None, vec![t.uri.clone()], t.uri, cx);
            }
            Item::Card(c) => {
                self.model.update(cx, |m, _| m.remember_search(&query));
                if play {
                    self.play(Some(c.uri), Vec::new(), String::new(), cx);
                } else if let Some(route) = Route::from_uri(&c.uri) {
                    self.go(route, cx);
                }
            }
        }
        cx.notify();
    }

    fn search_slot(&self, typed: bool, shown: bool, active: bool, focus: gpui::FocusHandle, cx: &mut Context<Self>) -> impl IntoElement {
        let spring = |on: bool| gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(px(if on { 1. } else { 0. }));
        let settle = move |v: gpui::Pixels, on: bool| if active { unpx(v).clamp(0., 1.) } else if on { 1. } else { 0. };
        let face = |id: &'static str, el: gpui::Div, show_when_typed: bool| {
            el.absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .with_spring(id, spring(typed), move |el, v| {
                    let k = settle(v, typed);
                    el.opacity(if show_when_typed { k } else { 1. - k })
                })
        };
        let keys = face("search-slot-keys", div().child(label(super::keys::SEARCH_KEYS, 11., FontWeight::SEMIBOLD, theme::text_2())), false);
        let clear = face("search-slot-x", div().child(icon("close", 14., theme::text_2())), true);
        let body = div()
            .id("search-slot")
            .relative()
            .overflow_hidden()
            .when(typed, |d| {
                d.cursor_pointer().hover(|s| s.bg(theme::track())).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&focus, cx);
                    this.search.update(cx, |s, cx| s.clear(&super::text_input::Clear, window, cx));
                }))
            })
            .child(keys)
            .child(clear)
            .with_spring("search-slot-morph", spring(typed), move |el, v| {
                let k = settle(v, typed);
                let lerp = |a: f32, b: f32| a + (b - a) * k;
                el.w(px(lerp(KEY_W, CLEAR_D)))
                    .h(px(lerp(KEY_H, CLEAR_D)))
                    .rounded(px(lerp(6., CLEAR_D / 2.)))
                    .bg(gpui::rgba(0xffffff00 | (lerp(20., 0.) as u32)))
            });
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .child(body)
            .with_spring("search-slot-in", spring(shown), move |el, v| el.right(px(SLOT_RIGHT - (1. - settle(v, shown)) * SLOT_OUT)))
    }

    pub(super) fn search_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search_focus = self.search.read(cx).focus_handle(cx);
        let focused = search_focus.is_focused(window);
        let lines = self.search_lines(cx);
        let open = focused && self.search_open && !lines.is_empty() && !cx.has_active_drag();
        let live = open || window.is_window_active();
        let room = (unpx(window.viewport_size().height) - TOP - MARGIN).max(BAR_H);
        let full = height(&lines).min(room);
        let target = px(if open { full } else { 0. });
        let spring = || gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(target);
        let hl = self.search_hl;

        let typed = !self.search.read(cx).text().is_empty();
        let hide_keys = self.model.read(cx).prefs.hide_shortcuts || self.at_booth(cx);
        let (focus, clear_focus) = (search_focus.clone(), search_focus);
        let pill = div()
            .id("search")
            .relative()
            .w(px(BAR_W))
            .h(px(BAR_H))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded_t(px(R))
            .overflow_hidden()
            .bg(theme::raised())
            .occlude()
            .when(focused && !open, |d| d.border_1().border_color(gpui::rgba(0xffffff33)))
            .when(!focused, |d| d.hover(|s| s.bg(theme::selected())))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                window.focus(&focus, cx);
                this.search_open = true;
                cx.notify();
            }))
            .child(icon("search", 18., theme::text_2()))
            .child(div().flex_1().min_w_0().mr(px(SLOT_ROOM)).child(self.search.clone()))
            .child(self.search_slot(typed, typed || (!focused && !hide_keys), window.is_window_active(), clear_focus, cx))
            .with_spring("search-pill", spring(), move |el, p| {
                let k = if live { (unpx(p) / R).clamp(0., 1.) } else { 0. };
                el.rounded_b(px(R * (1. - k)))
            });

        let mut footer = None;
        let mut rows: Vec<AnyElement> = Vec::new();
        for line in lines {
            match line {
                Line::Group(title) => rows.push(
                    div()
                        .h(px(GROUP_H))
                        .flex_none()
                        .px(px(12.))
                        .flex()
                        .items_end()
                        .pb(px(4.))
                        .child(label(title, 12., FontWeight::BOLD, theme::text_2()))
                        .into_any_element(),
                ),
                Line::Item(i, item @ Item::All(_)) => {
                    footer = Some(div().flex_none().px(px(PAD)).child(self.search_row(i, item, hl == Some(i), cx)));
                }
                Line::Item(i, item) => rows.push(self.search_row(i, item, hl == Some(i), cx)),
            }
        }

        let drop = div()
            .w(px(BAR_W))
            .overflow_hidden()
            .rounded_b(px(R))
            .bg(theme::raised())
            .child(
                div()
                    .relative()
                    .h(px(full))
                    .py(px(PAD))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("search-list")
                            .track_scroll(&self.search_scroll)
                            .overflow_y_scroll()
                            .flex_1()
                            .min_h_0()
                            .px(px(PAD))
                            .flex()
                            .flex_col()
                            .children(rows),
                    )
                    .child(super::library::rims(10., PAD, PAD, theme::raised()))
                    .children(footer),
            )
            .when(open, |d| d.occlude())
            .with_spring("search-drop", spring(), move |el, p| {
                let p = if live { unpx(p).max(0.) } else { 0. };
                let k = (p / full.max(1.)).clamp(0., 1.);
                let line = div()
                    .absolute()
                    .top_0()
                    .left(px(BAR_W * (1. - k) / 2.))
                    .w(px(BAR_W * k))
                    .h(px(1.))
                    .bg(gpui::rgba(0xffffff14))
                    .opacity(k);
                el.h(px(p)).opacity((p / R).min(1.)).child(line)
            });

        div()
            .relative()
            .child(pill)
            .child(div().absolute().top(px(BAR_H)).left_0().child(deferred(anchored().snap_to_window().child(drop)).with_priority(1)))
            .into_any_element()
    }

    fn search_row(&mut self, at: usize, item: Item, lit: bool, cx: &mut Context<Self>) -> AnyElement {
        let row = div()
            .id(("search-row", at))
            .group(ROW_GROUP)
            .min_h(px(item.height()))
            .py(px(4.))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .rounded(px(10.))
            .cursor_pointer()
            .when(lit, |d| d.bg(theme::selected()))
            .hover(|s| s.bg(theme::selected()));
        let picked = item.clone();
        let row = match &item {
            Item::Track(t) if self.at_booth(cx) => {
                let focus = self.search.read(cx).focus_handle(cx);
                row.on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus, cx))
                    .on_drag(SongDrag { song: Held::from(t), from: None }, SongDrag::ghost)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_search(picked.clone(), false, cx)))
            }
            _ => row.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.pick_search(picked.clone(), false, cx))),
        };
        match item {
            Item::Recent(q) => {
                let gone = q.clone();
                let focus = self.search.read(cx).focus_handle(cx);
                row.child(icon("recent", 16., theme::text_2()))
                    .child(div().flex_1().min_w_0().child(label(q, 14., FontWeight::NORMAL, theme::text())))
                    .child(
                        div()
                            .id(("search-forget", at))
                            .size(px(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(|s| s.bg(theme::raised()))
                            .child(icon("close", 14., theme::text_2()))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                window.focus(&focus, cx);
                                this.search_hl = None;
                                this.model.update(cx, |m, cx| {
                                    m.forget_search(&gone);
                                    cx.notify();
                                });
                            })),
                    )
                    .into_any_element()
            }
            Item::All(q) => row
                .child(div().size(px(36.)).flex().items_center().justify_center().child(icon("search", 16., theme::text_2())))
                .child(label(format!("See all results for \u{201c}{q}\u{201d}"), 14., FontWeight::SEMIBOLD, theme::text()))
                .into_any_element(),
            Item::Track(t) => {
                let cover = self.model.update(cx, |m, _| m.cover(t.cover.as_deref()));
                row.child(playable(art(cover, px(36.), px(6.)), px(6.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label(t.name.clone(), 14., FontWeight::SEMIBOLD, theme::text()))
                            .child(label(t.artist_line(), 12., FontWeight::NORMAL, theme::text_2())),
                    )
                    .into_any_element()
            }
            Item::Card(c) => {
                let cover = self.model.update(cx, |m, _| m.cover(c.thumb.as_deref().or(c.image.as_deref())));
                let radius = if c.round { px(18.) } else { px(6.) };
                let played = c.clone();
                let cover = playable(art(cover, px(36.), radius), radius).id(("search-play", at)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.pick_search(Item::Card(played.clone()), true, cx);
                    }),
                );
                row.child(cover)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label(c.name.clone(), 14., FontWeight::SEMIBOLD, theme::text()))
                            .when(!c.subtitle.is_empty(), |d| d.child(label(c.subtitle.clone(), 12., FontWeight::NORMAL, theme::text_2()))),
                    )
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_api::library::SearchResults;

    #[test]
    fn step_wraps_and_starts_from_the_ends() {
        assert_eq!(step(None, 1, 3), Some(0));
        assert_eq!(step(None, -1, 3), Some(2));
        assert_eq!(step(Some(2), 1, 3), Some(0));
        assert_eq!(step(Some(0), -1, 3), Some(2));
        assert_eq!(step(Some(1), 1, 0), None);
    }

    #[test]
    fn empty_query_lists_recent_and_typed_query_ends_with_see_all() {
        let recent = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(lines("", &recent, None).len(), 2);
        assert!(lines("", &[], None).is_empty());
        let t = Track { uri: String::new(), name: String::new(), artists: Vec::new(), album: None, duration_ms: 0, cover: None, art: None };
        let r = SearchResults { tracks: vec![t; 6], artists: vec![Card::default(); 1], ..Default::default() };
        let l = lines("x", &recent, Some(&r));
        let items = l.iter().filter(|l| matches!(l, Line::Item(..))).count();
        assert_eq!(items, SONGS + 1 + 1);
        assert!(matches!(l.last(), Some(Line::Item(i, Item::All(q))) if *i == items - 1 && q == "x"));
        assert_eq!(height(&l), 2. * PAD + 2. * GROUP_H + (SONGS + 1) as f32 * RESULT_H + ALL_H);
    }
}
