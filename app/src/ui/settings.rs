use gpui::{AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

use super::label;
use super::shell::Shell;
use super::theme;
use super::zoom::px;
use crate::backend::Msg;
use crate::setup::Step;
use crate::store::{CACHES, Prefs, ZOOMS};

type Edit = fn(&mut Prefs);

fn section(title: &str) -> gpui::Div {
    div().pt(px(8.)).child(label(SharedString::from(title.to_owned()), 22., FontWeight::BOLD, theme::text()))
}

#[cfg(target_os = "windows")]
const START_LABEL: &str = "Open Rustify when Windows starts";
#[cfg(target_os = "macos")]
const START_LABEL: &str = "Open Rustify when you log in";
#[cfg(target_os = "windows")]
const STARTUP_FAILED: &str = "Could not change the Windows startup setting";
#[cfg(target_os = "macos")]
const STARTUP_FAILED: &str = "Could not change the login item";
#[cfg(target_os = "windows")]
const TRAY_LABEL: &str = "Keep running in the tray when closed";
#[cfg(target_os = "macos")]
const TRAY_LABEL: &str = "Keep running in the menu bar when closed";

impl Shell {
    fn apply_pref(&mut self, edit: Edit, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            let before = m.prefs.clone();
            edit(&mut m.prefs);
            m.prefs.save();
            if m.prefs.start_with_windows != before.start_with_windows && !crate::system::set(m.prefs.start_with_windows) {
                m.prefs.start_with_windows = before.start_with_windows;
                m.prefs.save();
                m.handle(Msg::Notice(STARTUP_FAILED.into()), cx);
            }
            if m.prefs.cache() != before.cache() {
                m.handle(Msg::Notice("The new cache size applies after Rustify restarts".into()), cx);
            }
            cx.notify();
        });
        if super::zoom::set(self.model.read(cx).prefs.zoom()) {
            self.list_scroll.remeasure();
            cx.refresh_windows();
        }
        cx.notify();
    }

    fn switch_row(&mut self, id: &'static str, text: &'static str, on: bool, edit: Edit, cx: &mut Context<Self>) -> AnyElement {
        let track = super::switch(id, on).on_click(cx.listener(move |this, _, _, cx| this.apply_pref(edit, cx)));
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .py(px(6.))
            .child(label(text, 14., FontWeight::NORMAL, theme::text()))
            .child(track)
            .into_any_element()
    }

    fn choice_row(
        &mut self,
        id: &'static str,
        text: &'static str,
        options: Vec<(String, bool, Edit)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pills = options.into_iter().enumerate().map(|(i, (name, on, edit))| {
            div()
                .id((id, i))
                .px(px(14.))
                .py(px(6.))
                .rounded_full()
                .bg(if on { theme::accent() } else { theme::raised() })
                .hover(|s| s.bg(if on { theme::accent() } else { theme::selected() }))
                .cursor_pointer()
                .child(label(name, 13., FontWeight::BOLD, if on { theme::on_accent() } else { theme::text() }))
                .on_click(cx.listener(move |this, _, _, cx| this.apply_pref(edit, cx)))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .py(px(6.))
            .child(label(text, 14., FontWeight::NORMAL, theme::text()))
            .child(div().flex().gap(px(8.)).children(pills))
            .into_any_element()
    }

    pub(super) fn settings_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.model.read(cx).prefs.clone();
        let zoom = ZOOMS
            .iter()
            .map(|&z| {
                let edit: Edit = match z {
                    90 => |p| p.zoom_pct = 90,
                    115 => |p| p.zoom_pct = 115,
                    _ => |p| p.zoom_pct = 100,
                };
                (format!("{z}%"), p.zoom() == z, edit)
            })
            .collect();
        let cache = CACHES
            .iter()
            .map(|&c| {
                let edit: Edit = match c {
                    2048 => |p| p.cache_mb = 2048,
                    5120 => |p| p.cache_mb = 5120,
                    _ => |p| p.cache_mb = 1024,
                };
                (format!("{} GB", c / 1024), p.cache() == c, edit)
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(24.))
            .max_w(px(720.))
            .child(label("Settings", 32., FontWeight::BOLD, theme::text()))
            .child(section("Display"))
            .child(self.choice_row("set-zoom", "Zoom", zoom, cx))
            .child(self.switch_row("set-side", "Show Now playing when a song starts", p.open_side_on_play, |p| p.open_side_on_play = !p.open_side_on_play, cx))
            .child(self.switch_row("set-overlay", "Overlay above other windows", p.overlay, |p| p.overlay = !p.overlay, cx))
            .child(self.switch_row("set-keys", "Show keyboard shortcuts", !p.hide_shortcuts, |p| p.hide_shortcuts = !p.hide_shortcuts, cx))
            .child(self.switch_row("set-notify", "Notification on song change", p.notify_track_change, |p| p.notify_track_change = !p.notify_track_change, cx))
            .child(section("Playback"))
            .child(self.switch_row("set-autoplay", "Autoplay similar songs", !p.autoplay_off, |p| {
                p.autoplay_off = !p.autoplay_off;
                p.radio_asked = false;
            }, cx))
            .when(crate::effects::available(), |d| d.child(self.switch_row("set-dj", "DJ decks", p.dj, |p| p.dj = !p.dj, cx)))
            .when(crate::effects::available() && !p.dj, |d| {
                d.child(label("Spotify's rules don't let apps mix songs, and it may block your Spotify app. Turn this on at your own risk.", 12., FontWeight::NORMAL, theme::text_2()))
            })
            .when(crate::effects::available() && p.dj, |d| {
                d.child(
                    div().flex().items_center().justify_between().gap(px(16.)).py(px(6.)).child(label("Deck buttons, keys and mixing", 14., FontWeight::NORMAL, theme::text())).child(
                        super::setup::button("set-dj-more", "Open", false).self_center().on_click(cx.listener(|this, _, _, cx| {
                            this.show_dj_settings(true, cx);
                            this.go(crate::nav::Route::Dj, cx);
                        })),
                    ),
                )
            })
            .child(section("Startup and window"))
            .child(self.switch_row("set-start", START_LABEL, p.start_with_windows, |p| p.start_with_windows = !p.start_with_windows, cx))
            .child(self.switch_row("set-tray", TRAY_LABEL, p.close_to_tray, |p| p.close_to_tray = !p.close_to_tray, cx))
            .child(section("Spotify connection"))
            .child(self.connection_row(Step::App, "Client ID", "Change", cx))
            .child(self.connection_row(Step::Key, "Player key", "Replace", cx))
            .child(section("Storage"))
            .child(self.choice_row("set-cache", "Audio cache size", cache, cx))
            .into_any_element()
    }
}
