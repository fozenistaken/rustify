use gpui::{AnyElement, Context, FontWeight, IntoElement, MouseButton, ParentElement, SharedString, Styled, Window, div, prelude::*};

use super::dj_crate::{SHELF_W, SongDrag};
use super::pills::{OnPick, pills};
use super::pull::Pull;
use super::setup::button;
use super::side::Side;
use super::zoom::px;
use super::{Model, art, icon, label, theme};
use crate::effects::script::clean_name;
use crate::queue::Held;
use crate::sets::{Level, Set, Song};

fn small(id: impl Into<gpui::ElementId>, picture: &'static str, tip: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(theme::track()))
        .tooltip(super::tip(tip))
        .child(icon(picture, 13., theme::text_2()))
}

fn wide(id: &'static str, text: &'static str, primary: bool) -> gpui::Stateful<gpui::Div> {
    button(id, text, primary).flex_1().px(px(10.))
}

pub(super) fn mix_name(song: &Song, level: Level) -> String {
    if level >= Level::Advanced && song.recorded().is_some() {
        "As you played it".into()
    } else if level == Level::Custom && song.text.is_some() {
        "Your own mix".into()
    } else if song.style == crate::effects::script::Style::Cut {
        song.style.name().into()
    } else {
        format!("{} over {} beats", song.style.name(), song.beats)
    }
}

impl Side {
    fn on_sets(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Model, &mut Context<Model>)) {
        self.model.update(cx, |m, cx| {
            act(m, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn open_set(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        self.records.from = if id.is_some() { 16. } else { -16. };
        self.records.sure = false;
        self.on_sets(cx, |m, _| m.open_set(id));
    }

    pub(super) fn set_named(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = clean_name(name);
        self.on_sets(cx, |m, _| {
            if let Some(id) = m.sets.open.filter(|_| !name.is_empty()) {
                m.edit_set(id, |s| s.name = name);
            }
        });
    }

    pub(super) fn add_button(&self, i: usize, song: &Held, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.model.read(cx);
        let set = m.sets.open.and_then(|id| m.sets.get(id))?;
        let song = song.clone();
        let there = set.set.songs.iter().any(|s| s.held.uri == song.uri);
        let look = if there { small(("crate-add", i), "check", "In the open set. Click to add it again") } else { small(("crate-add", i), "plus", "Add to the open set") };
        Some(
            look.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.on_sets(cx, |m, cx| {
                        if m.add_to_set([song.clone()]) == 0 {
                            m.show_notice("This song can't go into the set".into(), cx);
                        }
                    });
                }))
                .into_any_element(),
        )
    }

    pub(super) fn add_all(&self, songs: Vec<Held>, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.model.read(cx).sets.open?;
        Some(
            button("crate-add-all", "Add all", false)
                .min_h(px(30.))
                .py(px(4.))
                .px(px(12.))
                .self_center()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let songs = songs.clone();
                    this.on_sets(cx, |m, cx| {
                        let (all, added) = (songs.len(), m.add_to_set(songs));
                        let left = if added < all { format!(". A set holds {}", crate::sets::SONGS_MOST) } else { String::new() };
                        m.show_notice(format!("Added {added} songs{left}"), cx);
                    });
                }))
                .into_any_element(),
        )
    }

    pub(super) fn sets_body(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let m = self.model.read(cx);
        let open = m.sets.open.and_then(|id| m.sets.get(id)).map(|k| (k.id, k.set.clone(), k.saved()));
        match open {
            Some((id, set, saved)) => self.one_set(id, set, saved, window, cx),
            None => self.all_sets(cx),
        }
    }

    fn all_sets(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let playing = self.model.read(cx).sets.play.as_ref().map(|p| p.id);
        let sets: Vec<_> = self.model.read(cx).sets.all.iter().map(|k| (k.id, k.set.name.clone(), k.set.songs.len(), k.set.songs.first().and_then(|s| s.held.cover.clone()))).collect();
        let rows: Vec<_> = sets
            .into_iter()
            .map(|(id, name, count, cover)| {
                let cover = self.model.update(cx, |m, _| m.cover(cover.as_deref()));
                div()
                    .id(("set", id))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .p(px(6.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::raised()))
                    .child(art(cover, px(40.), px(6.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(label(name, 14., FontWeight::SEMIBOLD, if playing == Some(id) { theme::accent() } else { theme::text() }))
                            .child(label(if count == 1 { "1 song".into() } else { format!("{count} songs") }, 12., FontWeight::NORMAL, theme::text_2())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.open_set(Some(id), cx)))
            })
            .collect();
        let make = wide("set-new", "New set", false).on_click(cx.listener(|this, _, _, cx| {
            this.records.from = 16.;
            this.on_sets(cx, |m, _| m.new_set());
        }));
        let paste = wide("set-paste", "Paste code", false).on_click(cx.listener(|this, _, _, cx| {
            this.records.from = 16.;
            let found = cx.read_from_clipboard().and_then(|c| c.text()).and_then(|t| Set::from_code(&t));
            this.on_sets(cx, |m, cx| match found {
                Some(mut set) => {
                    if set.name.is_empty() {
                        set.name = "Shared set".into();
                    }
                    m.add_set(set, false);
                }
                None => m.show_notice("Copy a set code first, then press Paste code".into(), cx),
            });
        }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex_none().flex().gap(px(8.)).child(make).child(paste))
            .child(div().id("sets").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows))
            .into_any_element()
    }

    fn one_set(&mut self, id: u64, set: Set, saved: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.records.named != Some(id) {
            self.records.named = Some(id);
            self.records.name.update(cx, |t, cx| t.set_text(&set.name, cx));
        }
        let play = self.model.read(cx).sets.play.as_ref().filter(|p| p.id == id).map(|p| (p.at, p.paused));
        let sure = self.records.sure;
        let share = small("set-share", "share", "Copy the code of this set").size(px(40.)).on_click(cx.listener(move |this, _, _, cx| {
            let code = this.model.read(cx).sets.get(id).map(|k| k.set.code()).unwrap_or_default();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(code));
            this.on_sets(cx, |m, cx| m.show_notice("Set code copied".into(), cx));
        }));
        let delete = if sure { button("set-delete", "Delete", false).px(px(12.)) } else { small("set-delete", "trash", "Delete this set").size(px(40.)) };
        let delete = delete.on_click(cx.listener(move |this, _, _, cx| {
            if !std::mem::replace(&mut this.records.sure, true) {
                cx.notify();
                return;
            }
            this.records.sure = false;
            this.records.from = -16.;
            this.on_sets(cx, |m, _| m.delete_set(id));
        }));
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(40.))
            .gap(px(2.))
            .child(small("set-back", "back", "All sets").on_click(cx.listener(|this, _, _, cx| this.open_set(None, cx))))
            .child(div().flex_1().min_w_0().h(px(36.)).px(px(10.)).flex().items_center().rounded(px(10.)).hover(|s| s.bg(theme::raised())).child(self.records.name.clone()))
            .when(saved && !set.songs.is_empty(), |d| d.child(share))
            .when(saved, |d| d.child(delete));
        let levels: Vec<(SharedString, OnPick)> = Level::ALL
            .into_iter()
            .map(|level| {
                let pick: OnPick = Box::new(cx.listener(move |this, _, _, cx| {
                    this.on_sets(cx, |m, _| {
                        m.edit_set(id, |s| s.level = level);
                        m.pull = m.pull.filter(|p| match p {
                            Pull::Mix(_) => level != Level::Auto,
                            Pull::Song(_) => level >= Level::Advanced,
                            _ => true,
                        });
                    })
                }));
                (level.name().into(), pick)
            })
            .collect();
        let at = Level::ALL.iter().position(|l| *l == set.level).unwrap_or(0);
        let levels = div().flex_none().p(px(4.)).rounded_full().bg(theme::card()).child(pills("set-level", levels, at, 0., false, Some(SHELF_W), window));
        let start = match play {
            None => wide("set-play", "Play", saved).on_click(cx.listener(move |this, _, _, cx| {
                this.on_sets(cx, |m, cx| {
                    m.play_set(id);
                    if m.sets.play.is_none() {
                        m.show_notice("Play on this computer to mix".into(), cx);
                    }
                })
            })),
            Some((_, true)) => wide("set-resume", "Resume set", true).on_click(cx.listener(|this, _, _, cx| this.on_sets(cx, |m, _| m.resume_set()))),
            Some((_, false)) => wide("set-stop", "Take over", false).on_click(cx.listener(|this, _, _, cx| this.on_sets(cx, |m, _| m.touch_decks()))),
        };
        let keep = wide("set-save", "Save", true).on_click(cx.listener(move |this, _, _, cx| this.on_sets(cx, |m, _| m.keep_set(id))));
        let acts = div().flex_none().flex().gap(px(8.)).when(!saved, |d| d.child(keep)).child(start);
        let current = play.and_then(|(at, _)| at);
        let last = set.songs.len().saturating_sub(1);
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, song) in set.songs.iter().enumerate() {
            rows.push(self.set_song(id, i, song, set.level, current == Some(i), cx));
            if i < last && set.level != Level::Auto {
                rows.push(self.set_mix(i, song, set.level, cx));
            }
        }
        let list = div().id("set-songs").flex_1().min_h_0().overflow_y_scroll().flex().flex_col();
        let list = if rows.is_empty() {
            list.pt(px(16.)).items_center().text_center().child(label("Press + on any song in Queue, Recent, Library or the search", 13., FontWeight::NORMAL, theme::text_2()))
        } else {
            list.children(rows)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(head)
            .child(levels)
            .when(!set.songs.is_empty(), |d| d.child(acts))
            .child(list)
            .into_any_element()
    }

    fn set_song(&mut self, id: u64, i: usize, song: &Song, level: Level, now: bool, cx: &mut Context<Self>) -> AnyElement {
        let held = song.held.clone();
        let cover = self.model.update(cx, |m, _| m.cover(held.cover.as_deref()));
        let on = self.model.read(cx).pull == Some(Pull::Song(i));
        let (load, drag) = (held.clone(), SongDrag { song: held.clone(), from: Some(i) });
        div()
            .id(("set-song", i))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .p(px(5.))
            .rounded(px(10.))
            .cursor_pointer()
            .when(on, |d| d.bg(theme::raised()))
            .hover(|s| s.bg(theme::raised()))
            .drag_over::<SongDrag>(|s, _, _, _| s.bg(theme::selected()))
            .on_drag(drag, SongDrag::ghost)
            .on_drop(cx.listener(move |this, d: &SongDrag, _, cx| {
                let Some(from) = d.from else { return };
                this.on_sets(cx, |m, _| {
                    m.pull = m.pull.filter(|p| !matches!(p, Pull::Mix(_) | Pull::Song(_)));
                    m.move_in_set(id, from, i);
                });
            }))
            .child(art(cover, px(36.), px(6.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(label(if held.name.is_empty() { "Loading".into() } else { held.name }, 13., FontWeight::SEMIBOLD, if now { theme::accent() } else { theme::text() }))
                    .when(!held.artists.is_empty(), |d| d.child(label(held.artists, 12., FontWeight::NORMAL, theme::text_2()))),
            )
            .when(level >= Level::Advanced, |d| {
                d.child(small(("set-edit", i), "edit", "Change how this song plays").on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.on_sets(cx, |m, _| m.toggle_pull(Pull::Song(i)));
                })))
            })
            .child(small(("set-remove", i), "close", "Take it out of the set").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.on_sets(cx, |m, _| {
                    m.pull = m.pull.filter(|p| !matches!(p, Pull::Mix(_) | Pull::Song(_)));
                    m.drop_from_set(id, i);
                });
            })))
            .on_click(cx.listener(move |this, _, _, cx| {
                let song = load.clone();
                this.on_sets(cx, |m, _| m.load_song(song, None));
            }))
            .into_any_element()
    }

    fn set_mix(&self, i: usize, song: &Song, level: Level, cx: &mut Context<Self>) -> AnyElement {
        let on = self.model.read(cx).pull == Some(Pull::Mix(i));
        div()
            .id(("set-mix", i))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .ml(px(14.))
            .px(px(8.))
            .py(px(5.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(on, |d| d.bg(theme::raised()))
            .hover(|s| s.bg(theme::raised()))
            .child(icon("slide", 14., if on { theme::accent() } else { theme::text_3() }))
            .child(div().flex_1().min_w_0().child(label(mix_name(song, level), 12., FontWeight::SEMIBOLD, if on { theme::text() } else { theme::text_2() })))
            .on_click(cx.listener(move |this, _, _, cx| this.on_sets(cx, |m, _| m.toggle_pull(Pull::Mix(i)))))
            .into_any_element()
    }
}
