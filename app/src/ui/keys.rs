use gpui::{Context, FontWeight, KeyDownEvent, ParentElement, Styled, Window, div};

use super::shell::Shell;
use super::zoom::px;
use super::{label, theme};

const SEEK_MS: f64 = 5000.;

pub(super) const SEARCH_KEYS: &str = concat!(command!(), " K");

const LEFT: [(&str, &str); 11] = [
    ("Play or pause", "Space"),
    ("Next song", concat!(command!(), " + Right")),
    ("Previous song", concat!(command!(), " + Left")),
    ("Forward 5 seconds", "Shift + Right"),
    ("Back 5 seconds", "Shift + Left"),
    ("Volume up", concat!(command!(), " + Up")),
    ("Volume down", concat!(command!(), " + Down")),
    ("Mute", "M"),
    ("Shuffle", concat!(command!(), " + S")),
    ("Repeat", concat!(command!(), " + R")),
    ("Like the playing song", concat!(option!(), " + Shift + B")),
];

const RIGHT: [(&str, &str); 13] = [
    ("Search", concat!(command!(), " + K")),
    ("Find in this list", concat!(command!(), " + F")),
    ("Back", concat!(option!(), " + Left")),
    ("Forward", concat!(option!(), " + Right")),
    ("Home", concat!(option!(), " + Shift + H")),
    ("Liked Songs", concat!(option!(), " + Shift + S")),
    ("Queue", concat!(option!(), " + Shift + Q")),
    ("Right panel", concat!(option!(), " + Shift + R")),
    ("Overlay", concat!(option!(), " + Shift + O")),
    ("Your Library", concat!(option!(), " + Shift + L")),
    ("New playlist", concat!(command!(), " + N")),
    ("Settings", concat!(command!(), " + ,")),
    ("Close what is open", "Esc"),
];

const EFFECTS: [(&str, &str); 4] = [("DJ decks", concat!(option!(), " + Shift + D")), ("Equalizer", concat!(option!(), " + Shift + T")), ("Effects", concat!(option!(), " + Shift + E")), ("Tap or hold an effect", "1 to 6, 8 to 0")];

fn column(rows: &[(&'static str, &'static str)]) -> gpui::Div {
    div().flex_1().flex().flex_col().gap(px(10.)).children(rows.iter().map(|(what, keys)| {
        div()
            .flex()
            .justify_between()
            .gap(px(12.))
            .child(label(*what, 14., FontWeight::NORMAL, theme::text()))
            .child(super::keycap(*keys))
    }))
}

pub(super) fn list() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(div().flex().gap(px(40.)).child(column(&if crate::effects::AVAILABLE { [&LEFT[..], &EFFECTS].concat() } else { LEFT.to_vec() })).child(column(&RIGHT)))
        .child(label("A right-click menu shows its own keys; they work while it is open.", 13., FontWeight::NORMAL, theme::text_2()))
}

impl Shell {
    pub(super) fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, mods) = (ev.keystroke.key.as_str(), ev.keystroke.modifiers);
        if ev.is_held || self.dialog.is_some() {
            return;
        }
        let (command, other) = if cfg!(target_os = "macos") { (mods.platform, mods.control) } else { (mods.control, mods.platform) };
        let only = |ctrl: bool, shift: bool| command == ctrl && mods.shift == shift && !mods.alt && !other;
        let used = if only(false, false) {
            self.answer_key(key, cx) || self.press_menu_key(key, window, cx) || (self.focus.is_focused(window) && (self.booth_key(key, cx) || self.pad_down(key, cx) || self.mute_at_booth(key, cx)))
        } else if only(true, false) && key == "n" {
            self.new_playlist(cx)
        } else if only(false, true) && matches!(key, "left" | "right") {
            self.seek_by(if key == "left" { -SEEK_MS } else { SEEK_MS }, cx);
            true
        } else if only(false, true) {
            self.press_menu_key(&format!("shift-{key}"), window, cx) || (self.focus.is_focused(window) && self.clear_cue_key(key, cx))
        } else {
            false
        };
        if used {
            cx.stop_propagation();
        }
    }

    fn mute_at_booth(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let mute = key == "m" && self.at_booth(cx);
        if mute {
            self.player(cx, |m| vec![m.toggle_mute()]);
        }
        mute
    }

    fn new_playlist(&mut self, cx: &mut Context<Self>) -> bool {
        self.model.update(cx, |m, cx| {
            let ready = m.signed_in();
            if ready {
                m.create_playlist(Vec::new());
                cx.notify();
            }
            ready
        })
    }

    fn seek_by(&mut self, ms: f64, cx: &mut Context<Self>) {
        self.player(cx, |m| m.playback.seek_by(ms, super::now_ms()).into_iter().collect());
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.asking.take().is_some() || self.desk.midi.asking.take().is_some() || self.dialog.take().is_some() || self.menu.take().is_some() || self.confirm_row.take().is_some() {
        } else if self.profile.open || self.lib_pick.open {
            self.profile.open = false;
            self.lib_pick.open = false;
        } else if self.model.read(cx).pull.is_some() {
            self.model.update(cx, |m, cx| {
                m.close_pull();
                cx.notify();
            });
        } else if self.model.read(cx).add_open || self.model.read(cx).devices_open || self.model.read(cx).fx_open {
            self.model.update(cx, |m, cx| {
                m.add_open = false;
                m.close_devices();
                m.close_fx();
                cx.notify();
            });
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }
}
