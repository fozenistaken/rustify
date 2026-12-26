use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnimationExt, AnyElement, Context, Focusable, FontWeight, IntoElement, MouseButton, ParentElement, SharedString, Styled,
    Window, div, prelude::*, relative,
};

use super::menu::Target;
use super::shell::{SearchFilter, Shell};
use super::tracks::{Sort, SortKey, view};
use super::{art, icon, label, theme};
use super::zoom::{px, unpx};
use crate::nav::Route;
use crate::state::fmt_time;
use crate::web_api::library::{Card, Header, Home, Library, Me, Track};

const ROW_H: f32 = 60.;

#[derive(Clone, Copy)]
enum RowKind {
    Numbered(usize),
    Plain,
}

impl RowKind {
    fn number(self) -> Option<usize> {
        match self {
            RowKind::Numbered(n) => Some(n),
            RowKind::Plain => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Description {
    uri: String,
    text: String,
    height: gpui::Pixels,
    ready: bool,
}

impl Description {
    fn show(&mut self, uri: &str, text: &str) -> gpui::Pixels {
        if self.uri != uri {
            *self = Self { uri: uri.to_owned(), ready: text.is_empty(), ..Self::default() };
        }
        if text.is_empty() {
            return gpui::Pixels::ZERO;
        }
        self.text = text.to_owned();
        self.height
    }

    fn measured(&mut self, height: gpui::Pixels) -> bool {
        let rounding = gpui::px(2.);
        if self.text.is_empty() || self.ready && (height - self.height).abs() < rounding {
            return false;
        }
        self.height = height;
        self.ready = true;
        true
    }
}

const CARD_W: f32 = 176.;
const HEADER_H: f32 = 192.;

pub fn recent_cards(home: &Home, lib: Option<&Library>, max: usize) -> Vec<Card> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in &home.recent {
        let from_lib = |uri: &str| {
            lib.and_then(|l| l.playlists.iter().chain(&l.albums).chain(&l.artists).find(|c| c.uri == uri).cloned())
        };
        let card = match r.context.as_deref() {
            Some(c) if c.starts_with("spotify:playlist:") || c.starts_with("spotify:artist:") => from_lib(c),
            _ => r.track.album.as_ref().map(|a| {
                from_lib(&a.uri).unwrap_or_else(|| Card {
                    uri: a.uri.clone(),
                    name: a.name.clone(),
                    subtitle: r.track.artist_line(),
                    image: r.track.art.clone(),
                    thumb: r.track.cover.clone(),
                    ..Default::default()
                })
            }),
        };
        if let Some(card) = card
            && seen.insert(card.uri.clone())
        {
            out.push(card);
            if out.len() == max {
                break;
            }
        }
    }
    out
}

pub fn total_length(ms: u64) -> String {
    let secs = ms / 1000;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("about {h} hr {m} min") } else { format!("{m} min {s} sec") }
}

fn title_size(title: &str) -> f32 {
    match title.chars().count() {
        0..=20 => 44.,
        21..=40 => 32.,
        _ => 24.,
    }
}

fn fold_title_size(title: &str) -> f32 {
    if title.chars().count() > 28 { 20. } else { 24. }
}

fn profile_header(me: &Me, playlists: usize, lib: Option<&Library>) -> Header {
    let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    Header {
        uri: format!("spotify:user:{}", me.id),
        kind: "Profile".into(),
        title: me.name.clone(),
        meta: lib.map_or_else(String::new, |l| {
            format!("{} · {}", count(playlists, "playlist"), count(l.artists.len(), "followed artist"))
        }),
        image: me.art.clone().or_else(|| me.image.clone()),
        round: true,
        ..Default::default()
    }
}

fn section(title: &str) -> gpui::Div {
    div().pt(px(8.)).child(label(SharedString::from(title.to_owned()), 22., FontWeight::BOLD, theme::text()))
}

impl Shell {
    pub(super) fn main_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, bool) {
        let route = self.model.read(cx).history.current().clone();
        match route {
            Route::Home => (self.home_page(cx), true),
            Route::Search(q) => (self.search_page(&q, window, cx), true),
            Route::Settings => (self.settings_page(cx), true),
            Route::Profile => (self.profile_page(cx), true),
            Route::Dj => (self.dj_page(window, cx), false),
            Route::Artist(_) => (self.artist_page(&route, cx), true),
            r => (self.track_page(&r, window, cx), false),
        }
    }

    fn card_grid(&mut self, prefix: &'static str, cards: Vec<Card>, cx: &mut Context<Self>) -> AnyElement {
        let covers: Vec<_> = self.model.update(cx, |m, _| cards.iter().map(|c| m.cover(c.image.as_deref())).collect());
        let body = |c: &Card, cover: AnyElement| {
            div()
                .w(px(CARD_W))
                .p(px(12.))
                .rounded(px(16.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(cover)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .line_height(relative(1.25))
                        .child(label(c.name.clone(), 14., FontWeight::BOLD, theme::text()))
                        .child(label(c.subtitle.clone(), 12., FontWeight::NORMAL, theme::text_2())),
                )
        };
        let origin = Rc::new(std::cell::Cell::new(gpui::Point::<gpui::Pixels>::default()));
        let mut ghosts = vec![{
            let origin = origin.clone();
            gpui::canvas(move |b, _, _| origin.set(b.origin), |_, _, _, _| {}).absolute().top_0().left_0().size_full().into_any_element()
        }];
        let mut cells = Vec::new();
        for (i, (c, cover)) in cards.into_iter().zip(covers).enumerate() {
            let key: SharedString = format!("{prefix}|{}", c.uri).into();
            let (at, origin) = (self.grid_at.clone(), origin.clone());
            let record = key.clone();
            ghosts.push(
                body(&c, art(cover.clone(), px(CARD_W - 24.), if c.round { px((CARD_W - 24.) / 2.) } else { px(12.) }))
                    .relative()
                    .child(
                        gpui::canvas(
                            move |b, window, _| {
                                let o = origin.get();
                                let p = (unpx(b.origin.x - o.x), unpx(b.origin.y - o.y));
                                if at.borrow_mut().insert(record, p) != Some(p) {
                                    window.refresh();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .into_any_element(),
            );
            let Some((x, y)) = self.grid_at.borrow().get(&key).copied() else { continue };
            let route = Route::from_uri(&c.uri);
            let uri = c.uri.clone();
            let menu_card = c.clone();
            let hero = self.hero(c.uri.clone(), super::hero::Rank::Card, cover, CARD_W - 24., if c.round { (CARD_W - 24.) / 2. } else { 12. });
            let card = body(&c, hero)
                .id((prefix, i))
                .relative()
                .bg(theme::card())
                .hover(|s| s.bg(theme::raised()))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| match route.clone() {
                    Some(r) => this.go(r, cx),
                    None => this.play(Some(uri.clone()), Vec::new(), String::new(), cx),
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_menu(e.position, Target::Card(menu_card.clone()), cx)),
                )
                .with_spring((key.clone(), 0usize), gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(px(y)), |el, y| el.top(y));
            cells.push(
                div()
                    .absolute()
                    .top_0()
                    .child(card)
                    .with_spring((key, 1usize), gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(px(x)), |el, x| el.left(x))
                    .into_any_element(),
            );
        }
        div()
            .relative()
            .child(div().relative().flex().flex_wrap().gap(px(12.)).opacity(0.).children(ghosts))
            .children(cells)
            .into_any_element()
    }

    fn track_row(
        &mut self,
        id: (&'static str, usize),
        kind: RowKind,
        t: &Track,
        context: Option<String>,
        uris: Rc<Vec<String>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let playing = self.model.read(cx).playback.uri() == Some(t.uri.as_str());
        let cover = self.model.update(cx, |m, _| m.cover(t.cover.as_deref()));
        let title_color = if playing { theme::accent() } else { theme::text() };
        let track = t.clone();
        let menu_track = t.clone();
        div()
            .id(id)
            .w_full()
            .min_h(px(ROW_H))
            .py(px(8.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(10.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::raised()))
            .children(kind.number().map(|n| {
                div()
                    .w(px(20.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_size(px(14.))
                    .text_color(if playing { theme::accent() } else { theme::text_2() })
                    .child(n.to_string())
            }))
            .child(art(cover, px(40.), px(6.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .line_height(relative(1.25))
                    .child(label(t.name.clone(), 14., FontWeight::MEDIUM, title_color).truncate())
                    .child(label(t.artist_line(), 13., FontWeight::NORMAL, theme::text_2()).truncate()),
            )
            .when(kind.number().is_some(), |d| {
                d.child(
                    div()
                        .w(relative(0.3))
                        .min_w_0()
                        .line_height(relative(1.25))
                        .child(label(t.album.as_ref().map(|a| a.name.clone()).unwrap_or_default(), 13., FontWeight::NORMAL, theme::text_2()).truncate()),
                )
            })
            .child(
                div()
                    .w(px(52.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_size(px(13.))
                    .text_color(theme::text_2())
                    .child(fmt_time(t.duration_ms as f64)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.play(context.clone(), uris.as_ref().clone(), track.uri.clone(), cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.open_menu(e.position, Target::Track(menu_track.clone()), cx)
                }),
            )
            .into_any_element()
    }

    fn top_result(&mut self, t: &Track, uris: Rc<Vec<String>>, cx: &mut Context<Self>) -> AnyElement {
        let playing = self.model.read(cx).playback.uri() == Some(t.uri.as_str());
        let running = playing && self.model.read(cx).playback.playing();
        let cover = self.model.update(cx, |m, _| m.cover(t.cover.as_deref()));
        let uri = t.uri.clone();
        let menu_track = t.clone();
        div()
            .id("s-top")
            .w_full()
            .p(px(16.))
            .flex()
            .items_center()
            .gap(px(16.))
            .rounded(px(14.))
            .bg(theme::raised())
            .cursor_pointer()
            .hover(|s| s.bg(theme::selected()))
            .child(art(cover, px(72.), px(8.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(label(t.name.clone(), 22., FontWeight::BOLD, if playing { theme::accent() } else { theme::text() }))
                    .child(label(format!("Song · {}", t.artist_line()), 13., FontWeight::NORMAL, theme::text_2())),
            )
            .child(
                div()
                    .size(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme::accent())
                    .child(icon(if running { "pause" } else { "play" }, 20., theme::on_accent())),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if playing {
                    this.toggle_play(cx);
                } else {
                    this.play(None, uris.as_ref().clone(), uri.clone(), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_menu(e.position, Target::Track(menu_track.clone()), cx)),
            )
            .into_any_element()
    }

    fn header(&mut self, h: &Header, length: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let meta = match length {
            Some(l) if !h.meta.is_empty() => format!("{} · {l}", h.meta),
            Some(l) => l,
            None => h.meta.clone(),
        };
        let cover = self.model.update(cx, |m, _| m.cover(h.image.as_deref()));
        let size = px(HEADER_H);
        let cover = if h.title == "Liked Songs" && h.image.is_none() {
            div()
                .size(size)
                .flex_none()
                .rounded(px(16.))
                .bg(theme::accent())
                .flex()
                .items_center()
                .justify_center()
                .child(icon("heart-fill", 72., theme::on_accent()))
                .into_any_element()
        } else {
            self.hero(h.uri.clone(), super::hero::Rank::Header, cover, HEADER_H, if h.round { HEADER_H / 2. } else { 16. })
        };
        div()
            .flex()
            .items_end()
            .gap(px(24.))
            .child(cover)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .min_w_0()
                    .child(label(h.kind.clone(), 13., FontWeight::SEMIBOLD, theme::text_2()))
                    .child(
                        div()
                            .line_height(relative(1.1))
                            .child(label(h.title.clone(), title_size(&h.title), FontWeight::BOLD, theme::text())),
                    )
                    .child(self.description(h))
                    .children((!meta.is_empty()).then(|| label(meta, 14., FontWeight::NORMAL, theme::text_2()))),
            )
            .into_any_element()
    }

    fn description(&self, h: &Header) -> AnyElement {
        let mut shown = self.description.borrow_mut();
        let target = shown.show(&h.uri, &h.description);
        let full = shown.height;
        let state = self.description.clone();
        let line = div()
            .flex_none()
            .overflow_hidden()
            .mt(px(-8.))
            .child(div().pt(px(8.)).child(label(shown.text.clone(), 14., FontWeight::NORMAL, theme::text_2())))
            .on_children_prepainted(move |children, window, _| {
                if state.borrow_mut().measured(children[0].size.height) {
                    window.request_animation_frame();
                }
            });
        if !shown.ready {
            return line.into_any_element();
        }
        line.with_spring(
            SharedString::from(format!("description|{}", h.uri)),
            gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(target),
            move |el, now| el.h(now.max(gpui::Pixels::ZERO)).opacity(if full > gpui::Pixels::ZERO { (now / full).clamp(0., 1.) } else { 0. }),
        )
        .into_any_element()
    }

    fn play_button(&self, id: &'static str, context: String, first: String, cx: &mut Context<Self>) -> impl IntoElement {
        let running = {
            let m = self.model.read(cx);
            m.plays_from(&context) && m.playback.playing()
        };
        div()
            .id(id)
            .size(px(52.))
            .flex_none()
            .rounded_full()
            .bg(theme::accent())
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon(if running { "pause" } else { "play" }, 22., theme::on_accent()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.model.read(cx).plays_from(&context) {
                    this.toggle_play(cx);
                } else {
                    this.play(Some(context.clone()), Vec::new(), first.clone(), cx);
                }
            }))
    }

    fn save_button(&self, uri: String, artist: bool, cx: &mut Context<Self>) -> AnyElement {
        let saved = self.model.read(cx).is_saved(&uri);
        let toggle = cx.listener(move |this, _, _, cx| {
            this.model.update(cx, |m, cx| {
                m.toggle_saved(uri.clone());
                cx.notify();
            })
        });
        if artist {
            div()
                .id("follow")
                .h(px(32.)).flex_none()
                .px(px(16.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(if saved { theme::text() } else { theme::text_3() })
                .text_size(px(13.))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .child(if saved { "Following" } else { "Follow" })
                .on_click(toggle)
                .into_any_element()
        } else {
            div()
                .id("save")
                .size(px(40.)).flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(|s| s.bg(theme::raised()))
                .child(icon(if saved { "liked" } else { "like" }, 28., if saved { theme::accent() } else { theme::text_2() }))
                .on_click(toggle)
                .into_any_element()
        }
    }

    fn sort_head(&self, id: &'static str, text: &'static str, key: SortKey, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let on = self.sort.key == key && key != SortKey::Default;
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(if on { theme::text() } else { theme::text_2() })
            .hover(|s| s.text_color(theme::text()))
            .child(text)
            .children(on.then(|| icon(if self.sort.reverse { "chevron-down" } else { "chevron-up" }, 14., theme::text())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sort = if key == SortKey::Default { Sort::default() } else { this.sort.click(key) };
                cx.notify();
            }))
    }

    fn track_page(&mut self, route: &Route, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page = self.model.read(cx).pages.get(route).cloned();
        let Some(page) = page else {
            let err = self.model.read(cx).page_errors.get(route).cloned();
            return div()
                .p(px(24.))
                .child(label(err.unwrap_or_default(), 14., FontWeight::NORMAL, theme::text_2()))
                .into_any_element();
        };
        let filter_text = self.filter.read(cx).text().to_owned();
        self.view = Rc::new(view(&page.tracks, self.sort, &filter_text));
        let uris = Rc::new(Vec::<String>::new());
        let context = Some(page.header.uri.clone());
        let playing_uri = self.model.read(cx).playback.uri().map(str::to_owned);
        let playing_at = playing_uri.and_then(|u| self.view.iter().position(|&i| page.tracks[i].uri == u));
        let first = page.tracks.first().map(|t| t.uri.clone()).unwrap_or_default();
        let filter_focus = self.filter.read(cx).focus_handle(cx);
        let focused = filter_focus.is_focused(window);

        let length = page.complete.then(|| total_length(page.tracks.iter().map(|t| t.duration_ms).sum()));
        let mine = self.model.read(cx).is_mine(page.header.owner_id.as_deref());
        let header = self.header(&page.header, length, cx);
        let header = if mine {
            let h = page.header.clone();
            div()
                .id("page-header")
                .cursor_pointer()
                .child(header)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_playlist(h.uri.clone(), h.title.clone(), h.description.clone(), window, cx)
                }))
                .into_any_element()
        } else {
            header
        };
        let top = self.list_scroll.logical_scroll_top();
        if self.bar_held.get().is_none() {
            self.folded = top.item_ix > 0 || unpx(top.offset_in_item) > 8.;
        }
        let scrolled = self.folded;
        let fold_cover = self.model.update(cx, |m, _| m.cover(page.header.image.as_deref()));
        let save = (!matches!(route, Route::Liked) && !mine).then(|| self.save_button(page.header.uri.clone(), false, cx));
        let shuffle_on = self.model.read(cx).playback.shuffle;
        let context_uri = page.header.uri.clone();
        let lead = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(16.))
            .child(self.play_button("page-play", page.header.uri.clone(), first, cx))
            .when(scrolled, |d| {
                d.child(super::menu::reveal(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(16.))
                        .children(fold_cover.map(|c| art(Some(c), px(40.), if page.header.round { px(20.) } else { px(8.) })))
                        .child(
                            label(page.header.title.clone(), fold_title_size(&page.header.title), FontWeight::BOLD, theme::text())
                                .min_w_0()
                                .line_height(relative(1.15)),
                        ),
                    "page-fold-title",
                    8.,
                ))
            });
        let actions = div()
            .flex()
            .flex_grow(1.)
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .id("page-shuffle")
                    .size(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(icon("shuffle", 24., if shuffle_on { theme::accent() } else { theme::text_2() }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |m, cx| {
                            m.playback.shuffle = true;
                            m.send([crate::player::Command::SetShuffle { enabled: true }]);
                            cx.notify();
                        });
                        this.play(Some(context_uri.clone()), Vec::new(), String::new(), cx);
                    })),
            )
            .children(save);

        let columns = div()
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(gpui::rgba(0xffffff14))
            .child(div().w(px(20.)).flex_none().flex().justify_end().child(self.sort_head("col-n", "#", SortKey::Default, cx)))
            .child(div().w(px(40.)).flex_none())
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center().gap(px(6.))
                    .child(self.sort_head("col-title", "Title", SortKey::Title, cx))
                    .child(div().text_size(px(13.)).text_color(theme::text_2()).child("·"))
                    .child(self.sort_head("col-artist", "Artist", SortKey::Artist, cx)),
            )
            .child(div().w(relative(0.3)).child(self.sort_head("col-album", "Album", SortKey::Album, cx)))
            .child(div().w(px(52.)).flex_none().flex().justify_end().child(self.sort_head("col-time", "Time", SortKey::Duration, cx).flex_row_reverse()));
        let actions = actions.child(div().flex_1()).child(div().flex_none().flex().items_center().gap(px(4.))
            .children(playing_at.map(|at| {
                div()
                    .id("locate")
                    .size(px(36.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(icon("locate", 18., theme::text_2()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let rows = (unpx(this.list_scroll.viewport_bounds().size.height) / ROW_H) as usize;
                        this.list_scroll.scroll_to(gpui::ListOffset { item_ix: at.saturating_sub(rows / 2), offset_in_item: px(0.) });
                        cx.notify();
                    }))
            }))
            .child(
                div()
                    .id("find")
                    .w(px(180.))
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_full()
                    .bg(theme::raised())
                    .when(focused, |d| d.border_1().border_color(theme::text()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&filter_focus, cx))
                    .child(icon("search", 16., theme::text_2()))
                    .child(self.filter.clone()),
            )
            );

        self.sync_list(route, window, cx);
        let list = gpui::list(
            self.list_scroll.clone(),
            cx.processor(move |this: &mut Shell, ix: usize, _window, cx| {
                if let Some((i, t)) = this.list_gone.at(ix).map(|l| l.item.clone()) {
                    let row = this.track_row(("row-gone", ix), RowKind::Numbered(i + 1), &t, context.clone(), uris.clone(), cx);
                    return this.list_gone.at(ix).map_or(div(), |l| l.fold(row, px(0.))).into_any_element();
                }
                let ix = this.list_gone.row(ix);
                let route = this.model.read(cx).history.current().clone();
                let track = {
                    let m = this.model.read(cx);
                    m.pages.get(&route).and_then(|p| this.view.get(ix).and_then(|&i| p.tracks.get(i).map(|t| (i, t.clone()))))
                };
                match track {
                    Some((i, t)) => this.track_row(("row", i), RowKind::Numbered(i + 1), &t, context.clone(), uris.clone(), cx),
                    None => div().into_any_element(),
                }
            }),
        )
        .w_full()
        .flex_1()
        .min_h_0();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(24.))
            .child(
                div()
                    .flex_none()
                    .overflow_hidden()
                    .child(header)
                    .with_spring("page-fold", gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(px(if scrolled { 0. } else { HEADER_H })), |el, h| {
                        let k = (unpx(h) / HEADER_H).clamp(0., 1.);
                        el.h(h.max(px(0.))).mb(px(-16. * (1. - k))).opacity(k)
                    }),
            )
            .child(div().flex().flex_wrap().items_center().gap(px(16.)).child(lead).child(actions))
            .child(columns)
            .child(div().relative().flex_1().min_h_0().flex().flex_col().child(list).child(super::library::rims(10., 0., 0., theme::panel())).child(super::scroll::bar(self.list_scroll.clone(), self.bar_held.clone()).right(px(-18.)).top_0().bottom_0()))
            .into_any_element()
    }

    fn sync_list(&mut self, route: &Route, window: &mut Window, cx: &mut Context<Self>) {
        for (from, at, track) in self.model.update(cx, |m, _| std::mem::take(&mut m.gone)) {
            let Some(row) = self.list_view.iter().position(|&i| i == at).filter(|_| from == *route) else { continue };
            let rest = self.list_view.iter().filter(|&&i| i != at).map(|&i| i - usize::from(i > at)).collect();
            self.list_view = Rc::new(rest);
            let slot = self.list_gone.slot(row);
            let height = self.list_scroll.bounds_for_item(slot).map_or(px(ROW_H), |b| b.size.height);
            self.list_gone.add(slot, (at, track), height);
        }
        for at in self.list_gone.take_done() {
            self.list_scroll.splice(at..at + 1, 0);
        }
        if *self.view != *self.list_view {
            let (old, new) = (self.list_view.len(), self.view.len());
            if self.view.starts_with(&self.list_view) {
                let end = old + self.list_gone.len();
                self.list_scroll.splice(end..end, new - old);
                let _ = self.list_scroll.clone().with_uniform_item_height(px(ROW_H));
            } else if self.list_view.starts_with(&self.view) && self.list_gone.len() == 0 {
                self.list_scroll.splice(new..old, 0);
            } else {
                self.list_gone.clear();
                self.list_scroll.reset_with_uniform_height(new, px(ROW_H));
            }
            self.list_view = self.view.clone();
        }
        for l in self.list_gone.iter() {
            self.list_scroll.remeasure_items(l.at..l.at + 1);
            window.request_animation_frame();
        }
    }

    fn artist_page(&mut self, route: &Route, cx: &mut Context<Self>) -> AnyElement {
        let Some(page) = self.model.read(cx).pages.get(route).cloned() else {
            let err = self.model.read(cx).page_errors.get(route).cloned().unwrap_or_default();
            return div().p(px(24.)).child(label(err, 14., FontWeight::NORMAL, theme::text_2())).into_any_element();
        };
        let header = self.header(&page.header, None, cx);
        let follow = self.save_button(page.header.uri.clone(), true, cx);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(24.))
            .child(header)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(self.play_button("artist-play", page.header.uri.clone(), String::new(), cx))
                    .child(follow),
            );
        for (i, (title, cards)) in page.shelves.into_iter().enumerate() {
            let prefix = ["shelf-a", "shelf-b", "shelf-c", "shelf-d"].get(i).copied().unwrap_or("shelf-e");
            body = body.child(section(&title)).child(self.card_grid(prefix, cards, cx));
        }
        body.into_any_element()
    }

    fn profile_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (me, profile, error, lib, playlists) = {
            let m = self.model.read(cx);
            (m.me.clone(), m.profile.clone(), m.profile_error.clone(), m.library.clone(), m.my_playlists())
        };
        let mut body = div().flex().flex_col().gap(px(16.)).p(px(24.));
        if let Some(me) = &me {
            body = body.child(self.header(&profile_header(me, playlists.len(), lib.as_ref()), None, cx));
        }
        if let (None, Some(e)) = (&profile, error) {
            body = body.child(label(SharedString::from(e), 15., FontWeight::NORMAL, theme::text_2()));
        }
        if let Some(p) = profile {
            if !p.artists.is_empty() {
                body = body.child(section("Top artists this month")).child(self.card_grid("top-artists", p.artists, cx));
            }
            if !p.tracks.is_empty() {
                let rows: Vec<_> = p
                    .tracks
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        self.track_row(("prof-top", i), RowKind::Numbered(i + 1), t, None, Rc::new(vec![t.uri.clone()]), cx)
                    })
                    .collect();
                body = body.child(section("Top songs this month")).child(div().flex().flex_col().children(rows));
            }
        }
        if !playlists.is_empty() {
            body = body.child(section("Playlists")).child(self.card_grid("profile-pl", playlists, cx));
        }
        if let Some(l) = lib
            && !l.artists.is_empty()
        {
            body = body.child(section("Following")).child(self.card_grid("following", l.artists, cx));
        }
        body.into_any_element()
    }

    fn home_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (home, lib, error) = {
            let m = self.model.read(cx);
            (m.home.clone(), m.library.clone(), m.home_error.clone())
        };
        let mut body = div().flex().flex_col().gap(px(16.)).p(px(24.));
        if let (None, Some(e)) = (&home, error) {
            body = body.child(label(SharedString::from(e), 15., FontWeight::NORMAL, theme::text_2()));
        }
        if let Some(h) = &home {
            let recent = recent_cards(h, lib.as_ref(), 8);
            if !recent.is_empty() {
                body = body.child(section("Recently played")).child(self.card_grid("recent", recent, cx));
            }
            if !h.top.is_empty() {
                let uris = Rc::new(h.top.iter().map(|t| t.uri.clone()).collect::<Vec<_>>());
                body = body.child(section("Your top songs this month"));
                let rows: Vec<_> = h
                    .top
                    .iter()
                    .enumerate()
                    .map(|(i, t)| self.track_row(("top", i), RowKind::Numbered(i + 1), t, None, uris.clone(), cx))
                    .collect();
                body = body.child(div().flex().flex_col().children(rows));
            }
        }
        if let Some(l) = lib
            && !l.playlists.is_empty()
        {
            body = body.child(section("Your playlists")).child(self.card_grid("home-pl", l.playlists.into_iter().take(12).collect(), cx));
        }
        body.into_any_element()
    }

    fn search_page(&mut self, q: &str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let results = self.model.read(cx).search.clone();
        let Some((shown, r)) = results else {
            return div().into_any_element();
        };
        let mut body = div().flex().flex_col().gap(px(16.)).p(px(16.));
        let stale = shown != q;
        let filter = self.search_filter;
        let chips: Vec<(gpui::SharedString, super::pills::OnPick)> = SearchFilter::ALL
            .into_iter()
            .map(|(which, text)| {
                let pick: super::pills::OnPick = Box::new(cx.listener(move |this, _, _, cx| {
                    this.search_filter = which;
                    cx.notify();
                }));
                (text.into(), pick)
            })
            .collect();
        let index = |f: SearchFilter| SearchFilter::ALL.iter().position(|(w, _)| *w == f).unwrap_or(0);
        let at = index(filter);
        if filter != self.search_shown {
            self.search_from = 24. * (at as f32 - index(self.search_shown) as f32).signum();
            self.search_shown = filter;
        }
        let all = filter == SearchFilter::All;
        if filter.shows(SearchFilter::Songs) && !r.tracks.is_empty() {
            let alone = |t: &Track| Rc::new(vec![t.uri.clone()]);
            let (skip, take) = if all { (1, 4) } else { (0, usize::MAX) };
            if all {
                body = body.child(self.top_result(&r.tracks[0], alone(&r.tracks[0]), cx));
            }
            let rows: Vec<_> = r
                .tracks
                .iter()
                .enumerate()
                .skip(skip)
                .take(take)
                .map(|(i, t)| self.track_row(("s-track", i), RowKind::Plain, t, None, alone(t), cx))
                .collect();
            if !rows.is_empty() {
                body = body.when(all, |b| b.child(section("Songs"))).child(div().flex().flex_col().children(rows));
            }
        }
        for (which, prefix, title, cards) in [
            (SearchFilter::Artists, "s-artist", "Artists", r.artists),
            (SearchFilter::Albums, "s-album", "Albums", r.albums),
            (SearchFilter::Playlists, "s-pl", "Playlists", r.playlists),
            (SearchFilter::Podcasts, "s-show", "Podcasts", r.shows),
            (SearchFilter::Audiobooks, "s-book", "Audiobooks", r.audiobooks),
        ] {
            if filter.shows(which) && !cards.is_empty() {
                body = body.when(all, |b| b.child(section(title))).child(self.card_grid(prefix, cards, cx));
            }
        }
        let body = div().overflow_hidden().when(stale, |d| d.opacity(0.6)).child(super::menu::slide(body, ("search-in", at), self.search_from, 0.));
        let sheet = super::pills::folder("search-tabs", chips, at, body, window);
        div().p(px(24.)).child(sheet).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_api::library::{Named, Recent};

    fn track(album: &str) -> Track {
        Track {
            uri: format!("spotify:track:{album}"),
            name: "t".into(),
            artists: vec![Named { name: "A".into(), uri: String::new() }],
            album: Some(Named { name: album.into(), uri: format!("spotify:album:{album}") }),
            duration_ms: 1,
            cover: None,
            art: Some("art".into()),
        }
    }

    #[test]
    fn description_unfolds_only_when_it_changes_on_the_open_page() {
        let (zero, line) = (gpui::px(0.), gpui::px(26.));
        let mut d = Description::default();
        d.show("a", "hello");
        assert!(!d.ready, "a page that opens with a description shows it at once");
        assert!(d.measured(line) && d.ready);
        assert!(!d.measured(gpui::px(27.)), "pixel rounding does not restart the motion");
        assert_eq!(d.show("a", ""), zero);
        assert_eq!(d.text, "hello", "the old text stays while it folds away");
        d.show("b", "");
        assert!(d.ready && d.text.is_empty());
        assert_eq!(d.show("b", "new"), zero);
        assert!(d.measured(line));
        assert_eq!(d.show("b", "new"), line);
    }

    #[test]
    fn the_profile_header_counts_own_playlists_and_followed_artists() {
        let me = Me { id: "u".into(), name: "Sample".into(), image: Some("small".into()), art: Some("large".into()) };
        let lib = Library { artists: vec![Card::default()], ..Default::default() };
        let h = profile_header(&me, 2, Some(&lib));
        assert_eq!((h.meta.as_str(), h.image.as_deref(), h.round), ("2 playlists · 1 followed artist", Some("large"), true));
        let old = Me { art: None, ..me };
        let h = profile_header(&old, 0, None);
        assert_eq!((h.meta.as_str(), h.image.as_deref()), ("", Some("small")));
    }

    #[test]
    fn total_length_reads_like_spotify() {
        assert_eq!(total_length(47 * 60_000 + 32_000), "47 min 32 sec");
        assert_eq!(total_length(2 * 3_600_000 + 15 * 60_000 + 59_000), "about 2 hr 15 min");
        assert_eq!(total_length(0), "0 min 0 sec");
    }

    #[test]
    fn recent_cards_dedupe_use_library_and_skip_unknown_playlists() {
        let lib = Library {
            playlists: vec![Card { uri: "spotify:playlist:mine".into(), name: "Mine".into(), subtitle: String::new(), ..Default::default() }],
            ..Default::default()
        };
        let home = Home {
            recent: vec![
                Recent { context: Some("spotify:playlist:mine".into()), track: track("x") },
                Recent { context: Some("spotify:playlist:mine".into()), track: track("y") },
                Recent { context: Some("spotify:playlist:editorial".into()), track: track("z") },
                Recent { context: None, track: track("b") },
                Recent { context: Some("spotify:album:b".into()), track: track("b") },
            ],
            top: Vec::new(),
        };
        let cards = recent_cards(&home, Some(&lib), 8);
        let names: Vec<_> = cards.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Mine", "b"]);
        assert_eq!(cards[1].image.as_deref(), Some("art"));
        assert_eq!(recent_cards(&home, Some(&lib), 1).len(), 1);
    }
}
