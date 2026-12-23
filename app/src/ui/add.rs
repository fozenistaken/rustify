use gpui::{Context, Focusable, FontWeight, IntoElement, ParentElement, Styled, Window, div, prelude::*};

use super::shell::Shell;
use super::{art, icon, label, theme};
use super::zoom::px;

const BODY_H: f32 = 340.;
const PAD: f32 = 16.;
pub(super) const VISIBLE: f32 = BODY_H + 2. * PAD;

fn mark(on: bool) -> gpui::AnyElement {
    if on {
        icon("liked", 20., theme::accent()).into_any_element()
    } else {
        div().size(px(18.)).m(px(1.)).flex_none().rounded_full().border_1().border_color(theme::text_2()).into_any_element()
    }
}

fn pick_row(id: impl Into<gpui::ElementId>, cover: gpui::AnyElement, name: String, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(52.))
        .px(px(6.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::raised()))
        .child(cover)
        .child(div().flex_1().min_w_0().child(label(name, 14., FontWeight::SEMIBOLD, theme::text())))
        .child(mark(on))
}

impl Shell {
    pub(super) fn add_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = self.model.read(cx);
        let open = m.add_open && self.lib_open;
        let track = m.playback.uri().map(str::to_owned);
        let saved = m.playback.saved.unwrap_or(false);
        let query = self.add_search.read(cx).text().to_lowercase();
        let lists: Vec<_> = m
            .my_playlists()
            .into_iter()
            .filter(|c| query.is_empty() || c.name.to_lowercase().contains(&query))
            .map(|c| {
                let on = track.as_deref().is_some_and(|t| m.in_playlist(&c.uri, t));
                (c, on)
            })
            .collect();
        let rows: Vec<_> = self.model.update(cx, |m, _| {
            lists.into_iter().map(|(c, on)| (m.cover(c.thumb.as_deref().or(c.image.as_deref())), c, on)).collect()
        });
        let search_focus = self.add_search.read(cx).focus_handle(cx);
        let focused = search_focus.is_focused(window);

        let head = div()
            .h(px(36.))
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .child(label("Add to playlist", 13., FontWeight::BOLD, theme::text()))
            .child(super::library::icon_button("add-close", "close").on_click(cx.listener(|this, _, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.add_open = false;
                    cx.notify();
                })
            })));
        let search = div()
            .id("add-search")
            .h(px(36.))
            .px(px(12.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .bg(theme::raised())
            .when(focused, |d| d.border_1().border_color(theme::text()))
            .cursor_text()
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| window.focus(&search_focus, cx))
            .child(icon("search", 16., theme::text_2()))
            .child(div().flex_1().min_w_0().child(self.add_search.clone()));
        let new_track = track.clone();
        let new_row = div()
            .id("add-new")
            .h(px(44.))
            .px(px(6.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .rounded(px(10.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::raised()))
            .child(div().size(px(40.)).flex().items_center().justify_center().child(icon("plus", 18., theme::text())))
            .child(label("New playlist", 14., FontWeight::SEMIBOLD, theme::text()))
            .on_click(cx.listener(move |this, _, _, cx| {
                let uris = new_track.clone().into_iter().collect();
                this.model.update(cx, |m, cx| {
                    m.create_playlist(uris);
                    cx.notify();
                })
            }));
        let liked_track = track.clone();
        let liked = pick_row(
            "add-liked",
            div()
                .size(px(40.))
                .rounded(px(8.))
                .bg(theme::accent())
                .flex()
                .items_center()
                .justify_center()
                .child(icon("heart-fill", 16., theme::on_accent()))
                .into_any_element(),
            "Liked Songs".to_owned(),
            saved,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            let Some(uri) = liked_track.clone() else { return };
            this.model.update(cx, |m, cx| {
                m.playback.saved = Some(!saved);
                m.request(crate::backend::Request::SetSaved(uri, !saved));
                cx.notify();
            })
        }));
        let list = div()
            .id("add-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(liked)
            .children(rows.into_iter().enumerate().map(|(i, (cover, c, on))| {
                let t = track.clone();
                pick_row(("add-pl", i), art(cover, px(40.), px(8.)), c.name.clone(), on).on_click(cx.listener(move |this, _, _, cx| {
                    let Some(t) = t.clone() else { return };
                    this.model.update(cx, |m, cx| {
                        m.toggle_in_playlist(&c.uri, &c.name, &t);
                        cx.notify();
                    })
                }))
            }));
        let body = div()
            .w_full()
            .p(px(PAD))
            .pb(px(PAD + super::library::RISE_JOIN))
            .bg(theme::bar())
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(head)
            .child(search)
            .child(new_row)
            .child(div().relative().flex_1().min_h_0().flex().flex_col().child(list).child(super::library::rims(10., 0., 0., theme::bar())))
            .when(open, |d| {
                d.on_mouse_down_out(cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.model.update(cx, |m, cx| {
                        m.add_open = false;
                        m.dismiss_at(e.position);
                        cx.notify();
                    })
                }))
            });
        super::library::rising("lib-add-h", open, VISIBLE, body)
    }
}
