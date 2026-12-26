use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use gpui::{
    AnimationExt, App, Bounds, Context, DispatchPhase, Entity, FontWeight, IntoElement, MouseButton, MouseMoveEvent, ParentElement, Pixels, Point, Render, Size, Styled, Task, Window, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, canvas, div, point, prelude::*, relative, size,
};

use super::player_bar::{PlayerBar, title_size};
use super::shell::Shell;
use super::zoom::px;
use super::{Model, art, label, theme};
use crate::tray::Action;

pub(super) use native::Grab;

const W: f32 = 316.;
const H: f32 = 104.;
const SMALL_W: f32 = 232.;
const COVER: f32 = 44.;
const PAD: f32 = 8.;
const GAP: f32 = 10.;
const CONTROLS_H: f32 = 40.;
const LINE_H: f32 = 9.;
const FOLD_AFTER: Duration = Duration::from_millis(350);
const EDGE: f32 = 24.;
const SETTLED: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct Fold {
    open: bool,
    left: Option<Instant>,
    shown: Rc<Cell<Option<Bounds<Pixels>>>>,
}

pub struct Overlay {
    bar: Entity<PlayerBar>,
    placing: Option<Task<()>>,
}

pub fn global_key(actions: async_channel::Sender<Action>) -> Option<GlobalHotKeyManager> {
    let keys = GlobalHotKeyManager::new().ok()?;
    keys.register(HotKey::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyO)).ok()?;
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state() == HotKeyState::Pressed {
            let _ = actions.try_send(Action::Overlay);
        }
    }));
    Some(keys)
}

pub fn is_all_that_is_open(cx: &App) -> bool {
    cx.windows().iter().all(|w| w.downcast::<Overlay>().is_some())
}

fn window_of<V: Render>(cx: &App) -> Option<WindowHandle<V>> {
    cx.windows().iter().find_map(|w| w.downcast())
}

pub fn toggle(cx: &mut App) {
    if let Some(shell) = window_of::<Shell>(cx) {
        let _ = shell.update(cx, |shell, _, cx| shell.model.update(cx, switch));
    }
}

fn switch(m: &mut Model, cx: &mut Context<Model>) {
    m.prefs.overlay = !m.prefs.overlay;
    m.prefs.save();
    cx.notify();
}

fn show_app(cx: &mut App) {
    crate::tray::show();
    if let Some(shell) = window_of::<Shell>(cx) {
        let _ = shell.update(cx, |_, window, _| window.activate_window());
    }
    cx.activate(true);
}

pub(super) fn follow(model: &Entity<Model>, cx: &mut App) {
    cx.observe(model, match_switch).detach();
    let model = model.clone();
    cx.defer(move |cx| match_switch(model, cx));
}

fn match_switch(model: Entity<Model>, cx: &mut App) {
    let (wanted, shown) = (model.read(cx).prefs.overlay, model.read(cx).overlay_shown);
    if wanted && !shown {
        model.update(cx, |m, _| m.overlay_shown = true);
        let opening = open(&model, cx);
        cx.spawn(async move |cx| {
            let failed = opening.await.is_err();
            model.update(cx, |m, cx| {
                if failed {
                    (m.prefs.overlay, m.overlay_shown) = (false, false);
                }
                cx.notify();
            });
        })
        .detach();
    } else if shown && !wanted && let Some(window) = window_of::<Overlay>(cx) {
        model.update(cx, |m, _| m.overlay_shown = false);
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
}

fn place(saved: Option<(f32, f32)>, size: Size<Pixels>, screens: &[Bounds<Pixels>], main: Bounds<Pixels>) -> Bounds<Pixels> {
    let at = |origin| Bounds { origin, size };
    saved
        .map(|(x, y)| at(point(gpui::px(x), gpui::px(y))))
        .filter(|b| screens.iter().any(|s| s.contains(&b.center())))
        .unwrap_or_else(|| at(point(main.right() - size.width - gpui::px(EDGE), main.top() + gpui::px(EDGE))))
}

fn open(model: &Entity<Model>, cx: &mut App) -> Task<gpui::Result<WindowHandle<Overlay>>> {
    let displays = cx.displays();
    let screens: Vec<_> = displays.iter().map(|d| d.bounds()).collect();
    let main = cx.primary_display().map(|d| d.visible_bounds()).unwrap_or_default();
    let bounds = place(model.read(cx).prefs.overlay_at, size(px(W), px(H)), &screens, main);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: false,
        kind: WindowKind::PopUp,
        is_resizable: false,
        is_minimizable: false,
        display_id: displays.iter().find(|d| d.bounds().contains(&bounds.center())).map(|d| d.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        inactive_frame_interval: None,
        ..Default::default()
    };
    let model = model.clone();
    cx.open_window(options, move |window, cx| {
        native::float(window, bounds, cx);
        cx.new(|cx| {
            cx.observe_window_bounds(window, Overlay::moved).detach();
            Overlay { bar: cx.new(|cx| PlayerBar::new(model, cx).into_overlay()), placing: None }
        })
    })
}

impl Overlay {
    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Point { x, y } = window.bounds().origin;
        let model = self.bar.read(cx).model.clone();
        self.placing = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SETTLED).await;
            model.update(cx, |m, _| {
                m.prefs.overlay_at = Some((x.into(), y.into()));
                m.prefs.save();
            });
        }));
    }
}

impl Render for Overlay {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().items_start().child(self.bar.clone())
    }
}

fn follow_mouse(grab: Rc<Cell<Option<Grab>>>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if e.pressed_button != Some(MouseButton::Left) {
                    grab.set(None);
                } else if let Some(held) = grab.get() {
                    native::drag(window, held, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

fn fit_window(open: bool, shown: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(
        move |card, window, cx| {
            let near = |a: Pixels, b: Pixels| (a - b).abs() < gpui::px(1.);
            let part = (!open && near(card.size.width, px(SMALL_W))).then_some(card);
            if (open || part.is_some()) && shown.replace(part) != part {
                native::show_only(window, part, cx);
            }
            if open && near(card.size.width, px(W)) && !near(card.size.height, window.viewport_size().height) {
                window.defer(cx, move |window, cx| native::resize(window, card.size, cx));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl PlayerBar {
    fn unfold(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if cfg!(target_os = "macos") || window.is_window_hovered() || self.grab.get().is_some() || self.held.is_some() {
            (self.fold.open, self.fold.left) = (true, None);
        } else if self.fold.open {
            match self.fold.left {
                Some(left) => self.fold.open = left.elapsed() < FOLD_AFTER,
                None => {
                    self.fold.left = Some(Instant::now());
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(FOLD_AFTER).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                }
            }
        }
        self.fold.open
    }

    pub(super) fn overlay(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let open = self.unfold(window, cx);
        let spring = || gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(gpui::px(if open { 1. } else { 0. }) * 100.);
        let between = |t: Pixels, small: f32, full: f32| px(small + (full - small) * (f32::from(t) / 100.));
        let seen = |t: Pixels| (f32::from(t) / 100.).clamp(0., 1.);
        let screen = window.display(cx).map(|d| d.bounds()).unwrap_or_default();
        let middle = window.bounds().center();
        let (right, low) = (middle.x > screen.center().x, middle.y > screen.center().y);

        let (item, position) = (self.model.read(cx).front().cloned(), self.position(cx));
        let cover = self.model.update(cx, |m, _| m.cover(item.as_ref().and_then(|i| i.cover("default"))));
        let names = div().w(px(SMALL_W - 2. * PAD - COVER - GAP - 4.)).flex_none().flex().flex_col().line_height(relative(1.2));
        let names = match &item {
            Some(i) => {
                let done = (position / i.duration_ms().max(1.)) as f32;
                names
                    .child(label(i.name().to_owned(), title_size(i.name()) - 3., FontWeight::BOLD, theme::text()))
                    .child(label(i.artists(), 11., FontWeight::NORMAL, theme::text_2()))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .overflow_hidden()
                            .child(
                                div().w_full().h(px(3.)).rounded(px(1.5)).bg(theme::track()).child(div().h_full().w(relative(done.clamp(0., 1.))).rounded(px(1.5)).bg(theme::text())),
                            )
                            .with_spring("overlay-line", spring(), move |el, t| el.h(between(t, LINE_H, 0.)).opacity(1. - seen(t))),
                    )
            }
            None => names.child(label("Nothing playing", 13., FontWeight::SEMIBOLD, theme::text_2())),
        };
        let small = |b: gpui::Stateful<gpui::Div>| b.size(px(32.)).flex_none().rounded(px(10.)).occlude();
        let controls = div()
            .overflow_hidden()
            .flex()
            .items_end()
            .gap(px(2.))
            .child(small(Self::prev(cx)))
            .child(small(self.play(cx)))
            .child(small(Self::next(cx)))
            .child(div().flex_1().h(px(32.)).mx(px(8.)).flex().items_center().child(self.seek(cx).flex_1().occlude()))
            .child(small(self.mute(cx)))
            .child(div().h(px(32.)).mr(px(6.)).flex().items_center().child(self.volume(cx).w(px(52.)).occlude()))
            .with_spring("overlay-controls", spring(), move |el, t| el.h(between(t, 0., CONTROLS_H)).opacity(seen(t)));
        let close = small(Self::button("overlay-close", "close", 14., theme::text_3()))
            .absolute()
            .top(px(PAD))
            .right(px(PAD))
            .on_click(cx.listener(|this, _, _, cx| this.model.update(cx, switch)))
            .with_spring("overlay-close-in", spring(), move |el, t| el.opacity(seen(t)));
        let card = div()
            .id("overlay")
            .relative()
            .flex_none()
            .overflow_hidden()
            .p(px(PAD))
            .flex()
            .flex_col()
            .rounded(px(16.))
            .bg(theme::bar())
            .text_color(theme::text())
            .font_family(theme::FONT)
            .on_mouse_down(MouseButton::Left, {
                let grab = self.grab.clone();
                move |_, window, _| grab.set(native::grab(window))
            })
            .child(follow_mouse(self.grab.clone()))
            .child(fit_window(open, self.fold.shown.clone()))
            .child(
                div()
                    .min_h(px(COVER))
                    .flex()
                    .items_center()
                    .gap(px(GAP))
                    .child(div().id("overlay-cover").occlude().cursor_pointer().child(art(cover, px(COVER), px(9.))).on_click(|_, _, cx| cx.defer(show_app)))
                    .child(names),
            )
            .child(controls)
            .when(open, |d| d.child(close))
            .with_spring("overlay-card", spring(), move |el, t| el.w(between(t, SMALL_W, W)));
        div().size_full().flex().when(right, |d| d.justify_end()).when(!low, |d| d.items_start()).when(low, |d| d.items_end()).child(card).into_any_element()
    }
}

#[cfg(target_os = "windows")]
mod native {
    use gpui::{App, Bounds, Pixels, Size, Window};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetCursorPos, GetWindowLongPtrW, GetWindowRect, MA_NOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowLongPtrW, SetWindowPos, WM_MOUSEACTIVATE, WS_CAPTION, WS_EX_NOACTIVATE, WS_POPUP,
    };

    pub type Grab = (i32, i32);

    unsafe extern "system" fn answer(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if msg == WM_MOUSEACTIVATE { MA_NOACTIVATE as LRESULT } else { unsafe { DefSubclassProc(h, msg, w, l) } }
    }

    fn scaled(window: &Window, v: Pixels) -> i32 {
        (f32::from(v) * window.scale_factor()).round() as i32
    }

    pub fn float(window: &Window, at: Bounds<Pixels>, cx: &App) {
        let Some(h) = crate::tray::hwnd(window) else { return };
        unsafe {
            SetWindowLongPtrW(h as _, GWL_EXSTYLE, GetWindowLongPtrW(h as _, GWL_EXSTYLE) | WS_EX_NOACTIVATE as isize);
            SetWindowLongPtrW(h as _, GWL_STYLE, WS_POPUP as isize | GetWindowLongPtrW(h as _, GWL_STYLE) & !(WS_CAPTION as isize));
            SetWindowSubclass(h as _, Some(answer), 1, 0);
        }
        let [x, y, w, tall] = [at.origin.x, at.origin.y, at.size.width, at.size.height].map(|v| scaled(window, v));
        put(h, (x, y, w, tall), SWP_FRAMECHANGED, cx);
    }

    fn cursor_and_corner(h: isize) -> (POINT, RECT) {
        let (mut at, mut outer) = (POINT::default(), RECT::default());
        unsafe {
            GetCursorPos(&mut at);
            GetWindowRect(h as _, &mut outer);
        }
        (at, outer)
    }

    fn put(h: isize, (x, y, w, tall): (i32, i32, i32, i32), part: u32, cx: &App) {
        cx.foreground_executor()
            .spawn(async move {
                unsafe { SetWindowPos(h as _, std::ptr::null_mut(), x, y, w, tall, part | SWP_NOZORDER | SWP_NOACTIVATE) };
            })
            .detach();
    }

    pub fn grab(window: &Window) -> Option<Grab> {
        let (at, outer) = cursor_and_corner(crate::tray::hwnd(window)?);
        Some((at.x - outer.left, at.y - outer.top))
    }

    pub fn drag(window: &Window, (x, y): Grab, cx: &App) {
        let Some(h) = crate::tray::hwnd(window) else { return };
        let at = cursor_and_corner(h).0;
        put(h, (at.x - x, at.y - y, 0, 0), SWP_NOSIZE, cx);
    }

    pub fn show_only(window: &Window, part: Option<Bounds<Pixels>>, cx: &App) {
        let Some(h) = crate::tray::hwnd(window) else { return };
        let part = part.map(|b| [b.left(), b.top(), b.right(), b.bottom()].map(|v| scaled(window, v)));
        cx.foreground_executor()
            .spawn(async move {
                unsafe { SetWindowRgn(h as _, part.map_or(std::ptr::null_mut(), |[left, top, right, bottom]| CreateRectRgn(left, top, right, bottom)), 1) };
            })
            .detach();
    }

    pub fn resize(window: &mut Window, size: Size<Pixels>, cx: &App) {
        let Some(h) = crate::tray::hwnd(window) else { return };
        put(h, (0, 0, scaled(window, size.width), scaled(window, size.height)), SWP_NOMOVE, cx);
    }
}

#[cfg(target_os = "macos")]
mod native {
    use gpui::{App, Bounds, Pixels, Size, Window};

    pub type Grab = ();

    pub fn float(_: &Window, _: Bounds<Pixels>, _: &App) {}

    pub fn grab(window: &Window) -> Option<Grab> {
        window.start_window_move();
        None
    }

    pub fn drag(_: &Window, _: Grab, _: &App) {}

    pub fn show_only(_: &Window, _: Option<Bounds<Pixels>>, _: &App) {}

    pub fn resize(window: &mut Window, size: Size<Pixels>, _: &App) {
        window.resize(size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_opens_where_it_was_left_unless_that_screen_is_gone() {
        let screen = |x: f32| Bounds { origin: point(gpui::px(x), gpui::px(0.)), size: size(gpui::px(1920.), gpui::px(1080.)) };
        let card = size(gpui::px(W), gpui::px(H));
        let at = |saved, screens: &[Bounds<Pixels>]| {
            let b = place(saved, card, screens, screen(0.));
            (f32::from(b.origin.x), f32::from(b.origin.y))
        };
        let corner = (1920. - W - EDGE, EDGE);
        assert_eq!(at(None, &[screen(0.)]), corner);
        assert_eq!(at(Some((2500., 90.)), &[screen(0.), screen(1920.)]), (2500., 90.));
        assert_eq!(at(Some((2500., 90.)), &[screen(0.)]), corner);
        assert_eq!(at(Some((-20., 90.)), &[screen(0.)]), (-20., 90.));
        assert_eq!(at(Some((-300., 90.)), &[screen(0.)]), corner);
    }
}
