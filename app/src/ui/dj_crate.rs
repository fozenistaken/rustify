use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, IntoElement, ListAlignment, ListState, MouseButton, ParentElement, SharedString, Styled, Window, div,
    prelude::*,
};

use super::pills::{OnPick, pills};
use super::side::{DragGhost, Side};
use super::text_input::{InputEvent, TextInput};
use super::zoom::px;
use super::{Model, art, icon, keycap, label, theme};
use crate::backend::Request;
use crate::nav::Route;
use crate::queue::Held;
use crate::web_api::library::Card;

const LIKED: &str = "spotify:user:me:collection";
const TYPING: Duration = Duration::from_millis(300);
pub(super) const SHELF_W: f32 = super::shell::SIDE_W - 40.;
const SHELVES: [(Shelf, &str); 4] = [(Shelf::Queue, "Queue"), (Shelf::Recent, "Recent"), (Shelf::Library, "Library"), (Shelf::Sets, "Sets")];

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Shelf {
    #[default]
    Queue,
    Recent,
    Library,
    Sets,
}

#[derive(Clone, PartialEq, Debug)]
enum Source {
    Found(String),
    Shelf(Shelf),
    Page(Route),
}

enum Line {
    Song(Held),
    List(Card),
}

pub(super) struct SongDrag {
    pub(super) song: Held,
    pub(super) from: Option<usize>,
}

impl SongDrag {
    pub(super) fn ghost(&self, _: gpui::Point<gpui::Pixels>, _: &mut Window, cx: &mut gpui::App) -> Entity<DragGhost> {
        let name = self.song.name.clone();
        cx.new(|_| DragGhost(name.into()))
    }
}

pub(super) struct Crate {
    pub(super) search: Entity<TextInput>,
    pub(super) name: Entity<TextInput>,
    pub(super) named: Option<u64>,
    pub(super) sure: bool,
    shelf: Shelf,
    page: Option<(Route, String)>,
    pub(super) from: f32,
    typed: usize,
    list: ListState,
    listed: Option<Source>,
}

impl Crate {
    pub(super) fn new(cx: &mut Context<Side>) -> Self {
        let search = cx.new(|cx| TextInput::new("Search for a song", cx));
        cx.subscribe(&search, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Changed(q) => this.crate_typed(q.trim().to_owned(), cx),
            InputEvent::Submit(_) => {
                let first = this.model.read_with(cx, |m, cx| match this.records.source(cx) {
                    found @ Source::Found(_) => song_at(m, &found, 0),
                    _ => None,
                });
                if let Some(song) = first {
                    this.load(song, cx);
                }
            }
            InputEvent::Step(_) | InputEvent::Lines(_) | InputEvent::Join => {}
        })
        .detach();
        let name = cx.new(|cx| TextInput::new("Name of the set", cx));
        cx.subscribe(&name, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(name) = e {
                this.set_named(name, cx);
            }
        })
        .detach();
        Self {
            search,
            name,
            named: None,
            sure: false,
            shelf: Shelf::default(),
            page: None,
            from: 0.,
            typed: 0,
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            listed: None,
        }
    }

    fn source(&self, cx: &gpui::App) -> Source {
        let query = self.search.read(cx).text().trim();
        match &self.page {
            _ if !query.is_empty() => Source::Found(query.to_owned()),
            Some((route, _)) if self.shelf == Shelf::Library => Source::Page(route.clone()),
            _ => Source::Shelf(self.shelf),
        }
    }
}

fn lists(m: &Model) -> impl Iterator<Item = &Card> {
    m.library.iter().flat_map(|l| l.playlists.iter().chain(&l.albums)).filter(|c| Route::from_uri(&c.uri).is_some())
}

fn count(m: &Model, source: &Source) -> Option<usize> {
    match source {
        Source::Found(q) => m.search.as_ref().filter(|(found, _)| found == q).map(|(_, r)| r.tracks.len()),
        Source::Shelf(Shelf::Queue) => Some(m.dj_queue().count()),
        Source::Shelf(Shelf::Recent) => m.home.as_ref().map(|h| h.recent.len()),
        Source::Shelf(Shelf::Library) => m.library.as_ref().map(|_| 1 + lists(m).count()),
        Source::Shelf(Shelf::Sets) => Some(m.sets.all.len()),
        Source::Page(route) => m.pages.get(route).map(|p| p.tracks.len()),
    }
}

fn song_at(m: &Model, source: &Source, i: usize) -> Option<Held> {
    match source {
        Source::Found(_) => m.search.as_ref().and_then(|(_, r)| r.tracks.get(i)).map(Held::from),
        Source::Shelf(Shelf::Queue) => m.dj_queue().nth(i).cloned(),
        Source::Shelf(Shelf::Recent) => m.home.as_ref().and_then(|h| h.recent.get(i)).map(|r| Held::from(&r.track)),
        Source::Shelf(Shelf::Library | Shelf::Sets) => None,
        Source::Page(route) => m.pages.get(route).and_then(|p| p.tracks.get(i)).map(Held::from),
    }
}

fn line_at(m: &Model, source: &Source, i: usize) -> Option<Line> {
    if *source != Source::Shelf(Shelf::Library) {
        return song_at(m, source, i).map(Line::Song);
    }
    let liked = || Card { uri: LIKED.into(), name: "Liked Songs".into(), ..Default::default() };
    if i == 0 { Some(Line::List(liked())) } else { lists(m).nth(i - 1).cloned().map(Line::List) }
}

impl Side {
    pub(super) fn at_crate(&self, cx: &gpui::App) -> bool {
        let m = self.model.read(cx);
        m.dj.is_some() && *m.history.current() == Route::Dj
    }

    fn load(&mut self, song: Held, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.load_song(song, None);
            cx.notify();
        });
    }

    fn crate_typed(&mut self, query: String, cx: &mut Context<Self>) {
        self.records.typed += 1;
        let turn = self.records.typed;
        cx.notify();
        if query.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING).await;
            let _ = this.update(cx, |this, cx| {
                if this.records.typed == turn {
                    this.model.read(cx).request(Request::Search(query));
                }
            });
        })
        .detach();
    }

    fn open_list(&mut self, card: &Card, cx: &mut Context<Self>) {
        let Some(route) = Route::from_uri(&card.uri) else { return };
        self.model.update(cx, |m, _| m.load_page(&route));
        (self.records.page, self.records.from) = (Some((route, card.name.clone())), 16.);
        cx.notify();
    }

    fn list_crate(&mut self, source: &Source, count: usize) {
        let records = &mut self.records;
        let before = records.list.item_count();
        if records.listed.as_ref() != Some(source) {
            records.list.reset(count);
            records.listed = Some(source.clone());
        } else if count > before {
            records.list.splice(before..before, count - before);
        } else if count < before {
            records.list.splice(count..before, 0);
            records.list.remeasure();
        }
    }

    fn crate_search(&self, typed: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let focus = self.records.search.read(cx).focus_handle(cx);
        let focused = focus.is_focused(window);
        let keys = !typed && !focused && !self.model.read(cx).prefs.hide_shortcuts;
        div()
            .id("crate-search")
            .flex_1()
            .min_w_0()
            .h(px(40.))
            .pl(px(12.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .cursor_text()
            .bg(theme::raised())
            .border_1()
            .border_color(if focused { gpui::rgba(0xffffff33) } else { gpui::rgba(0xffffff00) })
            .when(!focused, |d| d.hover(|s| s.bg(theme::selected())))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus, cx))
            .child(icon("search", 16., theme::text_2()))
            .child(div().flex_1().min_w_0().child(self.records.search.clone()))
            .when(keys, |d| d.child(keycap(super::keys::SEARCH_KEYS)))
            .when(typed, |d| {
                d.child(
                    div()
                        .id("crate-clear")
                        .size(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::track()))
                        .child(icon("close", 12., theme::text_2()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.records.search.update(cx, |s, cx| s.set_text("", cx));
                            this.crate_typed(String::new(), cx);
                        })),
                )
            })
    }

    fn crate_head(&self, source: &Source, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        match source {
            Source::Found(_) => None,
            Source::Page(_) => {
                let songs: Vec<Held> = (0..count(self.model.read(cx), source).unwrap_or(0)).filter_map(|i| song_at(self.model.read(cx), source, i)).collect();
                let all = (!songs.is_empty()).then(|| self.add_all(songs, cx)).flatten();
                let name = self.records.page.as_ref().map(|(_, name)| name.clone()).unwrap_or_default();
                Some(
                    div()
                        .id("crate-back")
                        .min_h(px(40.))
                        .py(px(6.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(12.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::raised()))
                        .child(icon("back", 16., theme::text_2()))
                        .child(div().flex_1().min_w_0().child(label(name, 14., FontWeight::BOLD, theme::text())))
                        .children(all)
                        .on_click(cx.listener(|this, _, _, cx| {
                            (this.records.page, this.records.from) = (None, -16.);
                            cx.notify();
                        }))
                        .into_any_element(),
                )
            }
            Source::Shelf(shelf) => {
                let at = |s: Shelf| SHELVES.iter().position(|(x, _)| *x == s).unwrap_or(0);
                let now = at(*shelf);
                let items: Vec<(SharedString, OnPick)> = SHELVES
                    .iter()
                    .enumerate()
                    .map(|(i, &(shelf, name))| {
                        let pick: OnPick = Box::new(cx.listener(move |this, _, _, cx| {
                            (this.records.shelf, this.records.from) = (shelf, if i < now { -16. } else { 16. });
                            if shelf == Shelf::Recent {
                                this.model.read(cx).request(Request::LoadHome);
                            }
                            cx.notify();
                        }));
                        (name.into(), pick)
                    })
                    .collect();
                let row = pills("crate-shelves", items, now, 0., false, Some(SHELF_W), window);
                Some(div().p(px(4.)).rounded_full().bg(theme::card()).child(row).into_any_element())
            }
        }
    }

    fn crate_row(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let source = self.records.source(cx);
        let Some(line) = line_at(self.model.read(cx), &source, i) else { return div().into_any_element() };
        let (name, below, cover, round) = match &line {
            Line::Song(s) => (s.name.clone(), s.artists.clone(), s.cover.clone(), 6.),
            Line::List(c) => (c.name.clone(), c.subtitle.clone(), c.thumb.clone().or_else(|| c.image.clone()), 6.),
        };
        let cover = self.model.update(cx, |m, _| m.cover(cover.as_deref()));
        let m = self.model.read(cx);
        let on_deck = matches!(&line, Line::Song(s) if m.dj.iter().flat_map(|d| d.songs.iter().flatten()).any(|x| x.uri == s.uri));
        let next = i == 0 && source == Source::Shelf(Shelf::Queue) && !m.prefs.hide_shortcuts;
        let liked = matches!(&line, Line::List(c) if c.uri == LIKED);
        let picture = if liked {
            div().size(px(40.)).flex_none().flex().items_center().justify_center().rounded(px(round)).bg(theme::raised()).child(icon("heart-fill", 18., theme::accent())).into_any_element()
        } else {
            art(cover, px(40.), px(round))
        };
        let row = div()
            .id(("crate-row", i))
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(6.))
            .rounded(px(10.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::raised()))
            .child(picture)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(label(name, 14., FontWeight::SEMIBOLD, if on_deck { theme::accent() } else { theme::text() }))
                    .when(!below.is_empty(), |d| d.child(label(below, 12., FontWeight::NORMAL, theme::text_2()))),
            )
            .when(next, |d| d.child(keycap(super::dj_keys::key_name(&super::dj_keys::key_of(&m.prefs, super::dj_keys::Act::Load)))));
        match line {
            Line::Song(song) => row
                .children(self.add_button(i, &song, cx))
                .on_drag(SongDrag { song: song.clone(), from: None }, SongDrag::ghost)
                .on_click(cx.listener(move |this, _, _, cx| this.load(song.clone(), cx)))
                .into_any_element(),
            Line::List(card) => row.on_click(cx.listener(move |this, _, _, cx| this.open_list(&card, cx))).into_any_element(),
        }
    }

    pub(super) fn crate_panel(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let source = self.records.source(cx);
        let m = self.model.read(cx);
        let found = count(m, &source);
        let empty = match (&source, found) {
            (Source::Page(route), None) => m.page_errors.get(route).cloned(),
            (Source::Found(_), Some(0)) => Some("No songs found".to_owned()),
            (Source::Shelf(Shelf::Queue), Some(0)) => Some("The queue is empty".to_owned()),
            (Source::Shelf(Shelf::Sets), _) => None,
            (_, Some(0)) => Some("No songs here".to_owned()),
            _ => None,
        };
        let sets = source == Source::Shelf(Shelf::Sets);
        self.list_crate(&source, found.unwrap_or(0));
        let head = self.crate_head(&source, window, cx);
        let typed = !self.records.search.read(cx).text().is_empty();
        let search = self.crate_search(typed, window, cx);
        let list = gpui::list(self.records.list.clone(), cx.processor(|this: &mut Self, i: usize, _, cx| this.crate_row(i, cx))).size_full();
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(super::library::rims(10., 0., 0., theme::panel()))
            .children(empty.map(|text| div().absolute().top(px(24.)).left_0().right_0().flex().justify_center().child(label(text, 14., FontWeight::NORMAL, theme::text_2()))));
        let place = SharedString::from(match &source {
            Source::Found(_) => "crate-found".to_owned(),
            other => format!("crate-{other:?}-{:?}", sets.then(|| self.model.read(cx).sets.open)),
        });
        let body = if sets { div().flex_1().min_h_0().child(self.sets_body(window, cx)) } else { body };
        div()
            .w(px(super::shell::SIDE_W))
            .h_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().w_full().flex().items_center().gap(px(8.)).child(search).child(div().size(px(36.)).flex_none()))
            .children(head)
            .child(super::menu::slide(body, place, self.records.from, 0.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_api::library::{Library, SearchResults, Track};

    fn track(uri: &str) -> Track {
        Track { uri: uri.into(), name: uri.to_uppercase(), cover: Some("small".into()), ..Default::default() }
    }

    #[test]
    fn every_shelf_gives_songs_that_can_go_on_a_deck() {
        let (tx, _rx) = async_channel::unbounded();
        let mut m = Model::new(tx);
        let found = Source::Found("glass".into());
        assert_eq!(count(&m, &found), None, "nothing is said before the answer is here");
        m.search = Some(("glas".into(), SearchResults { tracks: vec![track("old")], ..Default::default() }));
        assert_eq!(count(&m, &found), None, "an older answer is not shown for a newer question");
        m.search = Some(("glass".into(), SearchResults { tracks: vec![track("a"), track("b")], ..Default::default() }));
        assert_eq!(count(&m, &found), Some(2));
        let b = song_at(&m, &found, 1).unwrap();
        assert_eq!((b.uri.as_str(), b.name.as_str(), b.cover.as_deref()), ("b", "B", Some("small")));
        m.held.push(b.clone());
        assert_eq!(song_at(&m, &Source::Shelf(Shelf::Queue), 0), Some(b));

        let library = Source::Shelf(Shelf::Library);
        let card = |uri: &str| Card { uri: uri.into(), name: uri.into(), ..Default::default() };
        m.library = Some(Library { playlists: vec![card("spotify:playlist:pending:x"), card("spotify:playlist:p")], albums: vec![card("spotify:album:q")], ..Default::default() });
        assert_eq!(count(&m, &library), Some(3), "a playlist still being made cannot be opened");
        let uris: Vec<String> = (0..4).filter_map(|i| line_at(&m, &library, i)).map(|l| if let Line::List(c) = l { c.uri } else { String::new() }).collect();
        assert_eq!(uris, [LIKED, "spotify:playlist:p", "spotify:album:q"]);
        assert_eq!(Route::from_uri(LIKED), Some(Route::Liked));
    }
}
