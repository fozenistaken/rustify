#[cfg(target_os = "windows")]
use std::cell::Cell;
use std::cell::RefCell;

use gpui::{App, Window};
#[cfg(target_os = "windows")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, SetForegroundWindow, ShowWindow};

pub enum Action {
    Show,
    Quit,
    Overlay,
}

const SHOW_ID: &str = "rustify-show";
const QUIT_ID: &str = "rustify-quit";

thread_local! {
    static ICON: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
    #[cfg(target_os = "windows")]
    static HWND: Cell<isize> = const { Cell::new(0) };
}

pub fn listen(actions: async_channel::Sender<Action>) {
    let clicks = actions.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            let _ = clicks.try_send(Action::Show);
        }
    }));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        let action = if e.id.0 == QUIT_ID { Action::Quit } else { Action::Show };
        let _ = actions.try_send(action);
    })));
}

fn add_icon(icon: Option<Icon>) -> bool {
    let menu = Menu::new();
    let built = menu
        .append_items(&[&MenuItem::with_id(SHOW_ID, "Open Rustify", true, None), &MenuItem::with_id(QUIT_ID, "Quit", true, None)])
        .is_ok()
        .then_some(icon)
        .flatten()
        .and_then(|icon| TrayIconBuilder::new().with_tooltip("Rustify").with_icon(icon).with_menu(Box::new(menu)).with_menu_on_left_click(false).build().ok());
    let Some(tray) = built else { return false };
    ICON.with(|i| *i.borrow_mut() = Some(tray));
    true
}

#[cfg(target_os = "windows")]
pub fn hwnd(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
pub fn hide(window: &Window, _: &mut App) -> bool {
    let Some(h) = hwnd(window) else { return false };
    if !add_icon(Icon::from_resource(1, None).ok()) {
        return false;
    }
    HWND.with(|c| c.set(h));
    unsafe { ShowWindow(h as _, SW_HIDE) };
    true
}

#[cfg(target_os = "windows")]
pub fn show() {
    let h = HWND.with(|c| c.replace(0));
    ICON.with(|i| i.borrow_mut().take());
    if h != 0 {
        unsafe {
            ShowWindow(h as _, SW_SHOW);
            SetForegroundWindow(h as _);
        }
    }
}

#[cfg(target_os = "macos")]
fn menu_bar_icon() -> Option<Icon> {
    let bytes = include_bytes!("../assets/tray.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes.as_slice()));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(frame.buffer_size());
    Icon::from_rgba(pixels, frame.width, frame.height).ok()
}

#[cfg(target_os = "macos")]
pub fn hide(_: &Window, cx: &mut App) -> bool {
    if !add_icon(menu_bar_icon()) {
        return false;
    }
    cx.defer(|cx| cx.hide());
    true
}

#[cfg(target_os = "macos")]
pub fn show() {
    ICON.with(|i| i.borrow_mut().take());
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn the_menu_bar_icon_decodes() {
        assert!(super::menu_bar_icon().is_some());
    }
}
