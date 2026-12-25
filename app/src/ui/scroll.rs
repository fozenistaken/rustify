use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, DispatchPhase, HitboxBehavior, IntoElement, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollHandle, Styled, TouchPhase, Window, canvas, fill, point, size,
};

use super::theme;
use super::zoom::px;

const LINE: f32 = 100. / 3.;
const SETTLE: f32 = 0.06;
const FRAME: Duration = Duration::from_millis(16);
const BAR_W: f32 = 12.;
const THUMB_W: f32 = 6.;
const THUMB_MIN: f32 = 40.;

#[derive(Default)]
struct Glide {
    left: Point<f32>,
    stepped: Option<Instant>,
}

impl Glide {
    fn push(&mut self, by: Point<f32>) {
        let add = |left: f32, by: f32| if left * by < 0. { by } else { left + by };
        self.left = point(add(self.left.x, by.x), add(self.left.y, by.y));
    }

    fn step(&mut self, passed: Duration) -> Point<f32> {
        let share = 1. - (-passed.as_secs_f32() / SETTLE).exp();
        let part = |left: f32| if left.abs() < 0.5 { left } else { left * share };
        let step = point(part(self.left.x), part(self.left.y));
        self.left = point(self.left.x - step.x, self.left.y - step.y);
        step
    }
}

#[derive(Clone, Default)]
pub struct Wheel(Rc<RefCell<Glide>>);

impl Wheel {
    pub fn stop(&self) {
        self.0.borrow_mut().left = Point::default();
    }

    pub fn catch(&self) -> impl IntoElement {
        let wheel = self.clone();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                    let ScrollDelta::Lines(lines) = e.delta else { return };
                    if phase != DispatchPhase::Capture || cx.reduce_motion() {
                        return;
                    }
                    cx.stop_propagation();
                    let line = f32::from(px(LINE));
                    let resting = {
                        let mut glide = wheel.0.borrow_mut();
                        glide.push(point(lines.x * line, lines.y * line));
                        glide.stepped.is_none()
                    };
                    if resting {
                        wheel.roll(e.clone(), window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn roll(&self, mut e: ScrollEvent, window: &mut Window, _: &mut App) {
        let wheel = self.clone();
        self.0.borrow_mut().stepped.get_or_insert_with(|| Instant::now() - FRAME);
        window.on_next_frame(move |window, cx| {
            let step = {
                let mut glide = wheel.0.borrow_mut();
                if glide.left == Point::default() {
                    glide.stepped = None;
                    return;
                }
                let now = Instant::now();
                let passed = glide.stepped.replace(now).map_or(FRAME, |t| now - t);
                glide.step(passed)
            };
            e.delta = ScrollDelta::Pixels(point(gpui::px(step.x), gpui::px(step.y)));
            e.touch_phase = TouchPhase::Moved;
            window.dispatch_event(PlatformInput::Scroll(e.clone()), cx);
            wheel.roll(e, window, cx);
        });
    }
}

pub trait Scrolls: Clone + 'static {
    fn at(&self) -> Pixels;
    fn max(&self) -> Pixels;
    fn go(&self, at: Pixels);
}

impl Scrolls for ListState {
    fn at(&self) -> Pixels {
        -self.scroll_px_offset_for_scrollbar().y
    }
    fn max(&self) -> Pixels {
        self.max_offset_for_scrollbar().y
    }
    fn go(&self, at: Pixels) {
        self.set_offset_from_scrollbar(point(Pixels::ZERO, -at));
    }
}

impl Scrolls for ScrollHandle {
    fn at(&self) -> Pixels {
        -self.offset().y
    }
    fn max(&self) -> Pixels {
        self.max_offset().y
    }
    fn go(&self, at: Pixels) {
        self.set_offset(point(self.offset().x, -at));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Thumb {
    top: Pixels,
    height: Pixels,
}

fn thumb(tall: Pixels, at: Pixels, max: Pixels) -> Option<Thumb> {
    let height = (tall * (tall / (tall + max))).max(px(THUMB_MIN));
    (max > gpui::px(1.) && height < tall).then(|| Thumb { top: (tall - height) * (at / max).clamp(0., 1.), height })
}

fn place(tall: Pixels, height: Pixels, top: Pixels, max: Pixels) -> Pixels {
    max * (top / (tall - height)).clamp(0., 1.)
}

pub fn bar(of: impl Scrolls, held: Rc<Cell<Option<Pixels>>>) -> gpui::Canvas<gpui::Hitbox> {
    canvas(
        |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
        move |b, hitbox, window, _| {
            let (tall, max) = (b.size.height, of.max());
            let Some(Thumb { top, height }) = thumb(tall, of.at(), max) else { return };
            let view = window.current_view();
            let lit = held.get().is_some() || hitbox.is_hovered(window);
            let shape = Bounds::new(point(b.origin.x + (b.size.width - px(THUMB_W)) / 2., b.origin.y + top), size(px(THUMB_W), height));
            window.paint_quad(fill(shape, if lit { theme::text_3() } else { theme::track() }).corner_radii(px(THUMB_W / 2.)));

            let (grab, on_grab) = (held.clone(), of.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hitbox.is_hovered(window) {
                    let y = e.position.y - b.origin.y;
                    let inside = if y >= top && y < top + height { y - top } else { height / 2. };
                    grab.set(Some(inside));
                    on_grab.go(place(tall, height, y - inside, max));
                    cx.stop_propagation();
                    cx.notify(view);
                }
            });
            let (drag, over) = (held.clone(), b);
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if let Some(inside) = drag.get() {
                    of.go(place(tall, height, e.position.y - b.origin.y - inside, max));
                    cx.notify(view);
                } else if over.contains(&e.position) != lit {
                    cx.notify(view);
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left && held.take().is_some() {
                    cx.notify(view);
                }
            });
        },
    )
    .absolute()
    .w(px(BAR_W))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notch_glides_to_its_full_distance_and_turning_back_is_instant() {
        let mut glide = Glide::default();
        glide.push(point(0., -100.));
        let steps: Vec<f32> = (0..60).map(|_| glide.step(FRAME).y).take_while(|s| *s != 0.).collect();
        assert!((steps.iter().sum::<f32>() + 100.).abs() < 0.01);
        assert!((8..30).contains(&steps.len()), "{} frames", steps.len());
        assert!(steps[0] < -15. && steps[0] > -40., "it starts at once without a jump: {}", steps[0]);
        glide.push(point(0., -100.));
        glide.step(FRAME);
        glide.push(point(0., 100.));
        assert_eq!(glide.left.y, 100.);
    }

    #[test]
    fn a_notch_never_lands_rows_on_each_other() {
        assert_ne!((LINE * 3.).round() as i32 % 60, 0);
    }

    #[test]
    fn the_thumb_shows_the_place_and_dragging_it_goes_there() {
        let p = gpui::px;
        assert_eq!(thumb(p(400.), p(0.), p(0.)), None, "nothing to scroll");
        let t = thumb(p(400.), p(200.), p(400.)).unwrap();
        assert_eq!(t, Thumb { top: p(100.), height: p(200.) });
        assert_eq!(place(p(400.), t.height, t.top, p(400.)), p(200.));
        assert_eq!(place(p(400.), t.height, p(999.), p(400.)), p(400.));
        assert_eq!(thumb(p(400.), p(0.), p(90_000.)).unwrap().height, px(THUMB_MIN));
    }
}
