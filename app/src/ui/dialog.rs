use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, Entity, Focusable, FontWeight, IntoElement, MouseButton, ParentElement, Styled,
    Window, deferred, div, ease_out_quint, prelude::*,
};

use super::shell::Shell;
use super::text_input::TextInput;
use super::{label, theme};
use super::zoom::px;
use crate::backend::Request;
use crate::web_api::library::PlaylistChanges;

pub(super) enum Dialog {
    Edit { uri: String, name: String, description: String },
    Delete { uri: String, name: String },
    Keys,
}

pub(super) fn changes(old_name: &str, old_desc: &str, name: &str, desc: &str) -> Option<PlaylistChanges> {
    let name = name.trim();
    let desc = desc.trim();
    let c = PlaylistChanges {
        name: (!name.is_empty() && name != old_name).then(|| name.to_owned()),
        description: (desc != old_desc).then(|| desc.to_owned()),
        public: None,
    };
    (c.name.is_some() || c.description.is_some()).then_some(c)
}

pub(super) fn button(id: &'static str, text: &str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(40.))
        .px(px(20.))
        .flex()
        .items_center()
        .rounded_full()
        .cursor_pointer()
        .text_size(px(14.))
        .font_weight(FontWeight::BOLD)
        .when(primary, |d| d.bg(theme::text()).text_color(theme::on_accent()))
        .when(!primary, |d| d.text_color(theme::text()).hover(|s| s.bg(theme::selected())))
        .child(text.to_owned())
}

fn field(id: &'static str, input: &Entity<TextInput>, window: &mut Window, cx: &mut Context<Shell>) -> impl IntoElement {
    let focus = input.read(cx).focus_handle(cx);
    let focused = focus.is_focused(window);
    div()
        .id(id)
        .h(px(40.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(10.))
        .bg(theme::raised())
        .border_1()
        .border_color(if focused { theme::text() } else { gpui::rgba(0xffffff14) })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus, cx))
        .child(input.clone())
}

impl Shell {
    pub(super) fn edit_playlist(&mut self, uri: String, name: String, description: String, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_name.update(cx, |i, cx| i.set_text(&name, cx));
        self.edit_desc.update(cx, |i, cx| i.set_text(&description, cx));
        let focus = self.edit_name.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.dialog_seq += 1;
        self.dialog = Some(Dialog::Edit { uri, name, description });
        self.menu = None;
        cx.notify();
    }

    pub(super) fn ask_delete(&mut self, uri: String, name: String, cx: &mut Context<Self>) {
        let in_list = self.lib_open
            && self.lib_filter == super::shell::LibFilter::Playlists
            && !self.model.read(cx).prefs.lib_grid
            && self.lib_search.read(cx).text().is_empty();
        if in_list {
            self.confirm_row = Some(uri);
        } else {
            self.dialog_seq += 1;
            self.dialog = Some(Dialog::Delete { uri, name });
        }
        self.menu = None;
        cx.notify();
    }

    pub(super) fn toggle_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = match self.dialog.take() {
            Some(Dialog::Keys) => None,
            Some(other) => Some(other),
            None => {
                self.dialog_seq += 1;
                self.menu = None;
                window.focus(&self.focus, cx);
                Some(Dialog::Keys)
            }
        };
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        cx.notify();
    }

    pub(super) fn save_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Edit { uri, name, description }) = self.dialog.take() else { return };
        let (new_name, new_desc) = (self.edit_name.read(cx).text().to_owned(), self.edit_desc.read(cx).text().to_owned());
        if let Some(c) = changes(&name, &description, &new_name, &new_desc) {
            self.model.update(cx, |m, cx| {
                m.rename_playlist(&uri, c.name.as_deref(), c.description.as_deref());
                m.request(Request::UpdatePlaylist(uri.clone(), c));
                cx.notify();
            });
        }
        cx.notify();
    }

    pub(super) fn dialog_layer(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let card = div()
            .id("dialog")
            .key_context("Dialog")
            .w(px(if matches!(dialog, Dialog::Keys) { 720. } else { 440. }))
            .p(px(24.))
            .rounded(px(20.))
            .bg(theme::card())
            .border_1()
            .border_color(gpui::rgba(0xffffff14))
            .flex()
            .flex_col()
            .gap(px(14.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let card = match dialog {
            Dialog::Edit { .. } => card
                .child(label("Edit details", 22., FontWeight::BOLD, theme::text()))
                .child(field("edit-name", &self.edit_name, window, cx))
                .child(field("edit-desc", &self.edit_desc, window, cx))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(button("d-cancel", "Cancel", false).on_click(cx.listener(|this, _, _, cx| this.close_dialog(cx))))
                        .child(button("d-save", "Save", true).on_click(cx.listener(|this, _, _, cx| this.save_dialog(cx)))),
                ),
            Dialog::Keys => card.child(label("Keyboard shortcuts", 22., FontWeight::BOLD, theme::text())).child(super::keys::list()),
            Dialog::Delete { uri, name } => {
                let uri = uri.clone();
                card.child(label("Delete from Your Library?", 22., FontWeight::BOLD, theme::text()))
                    .child(label(format!("This will delete {name} from Your Library."), 14., FontWeight::NORMAL, theme::text_2()))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(button("d-cancel", "Cancel", false).on_click(cx.listener(|this, _, _, cx| this.close_dialog(cx))))
                            .child(button("d-delete", "Delete", true).bg(theme::danger()).text_color(theme::text()).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.model.update(cx, |m, cx| {
                                        m.delete_playlist(&uri);
                                        cx.notify();
                                    });
                                    this.close_dialog(cx);
                                }),
                            )),
                    )
            }
        };
        let seq = self.dialog_seq;
        let layer = div()
            .id("dialog-dim")
            .absolute()
            .inset_0()
            .bg(gpui::rgba(0x000000a0))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_dialog(cx)))
            .child(card.with_animation(
                ("dialog-card", seq),
                Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                |el, d| el.mt(px((1. - d) * 12.)),
            ))
            .with_animation(("dialog-in", seq), Animation::new(Duration::from_millis(140)), |el, d| el.opacity(d));
        Some(deferred(layer).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_changes_are_sent() {
        assert!(changes("A", "d", " A ", "d").is_none());
        let c = changes("A", "d", "B", "d").unwrap();
        assert_eq!((c.name.as_deref(), c.description.as_deref()), (Some("B"), None));
        let c = changes("A", "d", "", "").unwrap();
        assert_eq!((c.name, c.description.as_deref()), (None, Some("")));
    }
}
