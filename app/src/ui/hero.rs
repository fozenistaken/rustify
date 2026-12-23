use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{AnimationExt, AnyElement, Bounds, Image, IntoElement, ParentElement, Pixels, SharedString, Styled, Window, div, prelude::*};

use super::art;
use super::shell::Shell;
use super::zoom::{px, unpx};
use crate::nav::Route;

const FLY: Duration = Duration::from_millis(650);
const WAIT: Duration = Duration::from_secs(2);
const WHOLE: f32 = 0.98;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Rank {
    Rail,
    Row,
    Card,
    Header,
}

#[derive(Clone)]
struct Spot {
    bounds: Bounds<Pixels>,
    image: Option<Arc<Image>>,
    radius: f32,
    rank: Rank,
    shown: f32,
}

struct Flight {
    key: SharedString,
    from: Spot,
    to: Option<Spot>,
    entering: bool,
    asked: Instant,
    landed: Option<Instant>,
    seq: usize,
}

#[derive(Default)]
pub(super) struct Heroes {
    now: Rc<RefCell<HashMap<SharedString, Vec<Spot>>>>,
    route: Option<Route>,
    flight: Option<Flight>,
    seq: usize,
}

pub(super) fn key_of(route: &Route) -> Option<SharedString> {
    let (kind, id) = match route {
        Route::Playlist(id) => ("playlist", id),
        Route::Album(id) => ("album", id),
        Route::Artist(id) => ("artist", id),
        Route::Show(id) => ("show", id),
        _ => return None,
    };
    Some(format!("spotify:{kind}:{id}").into())
}

fn best<'a>(spots: &'a [Spot], under: Option<gpui::Point<Pixels>>) -> Option<&'a Spot> {
    under
        .and_then(|p| spots.iter().find(|s| s.shown >= WHOLE && s.bounds.contains(&p)))
        .or_else(|| spots.iter().filter(|s| s.shown >= WHOLE).max_by_key(|s| s.rank))
}

fn shown(bounds: Bounds<Pixels>, mask: Bounds<Pixels>) -> f32 {
    let area = |b: Bounds<Pixels>| f32::from(b.size.width).max(0.) * f32::from(b.size.height).max(0.);
    let full = area(bounds);
    if full <= 0. { 0. } else { area(bounds.intersect(&mask)) / full }
}

impl Heroes {
    pub(super) fn frame(&mut self, route: &Route, window: &mut Window) {
        let last = std::mem::take(&mut *self.now.borrow_mut());
        if self.route.as_ref() != Some(route) {
            if let Some(old) = self.route.replace(route.clone()) {
                let mouse = window.mouse_position();
                self.flight = [(key_of(route), true), (key_of(&old), false)].into_iter().find_map(|(key, entering)| {
                    let key = key?;
                    let from = best(last.get(&key)?, Some(mouse))?.clone();
                    self.seq += 1;
                    Some(Flight { key, from, to: None, entering, asked: Instant::now(), landed: None, seq: self.seq })
                });
            }
        } else if let Some(f) = &mut self.flight
            && f.to.is_none()
            && let Some(to) = last
                .get(&f.key)
                .and_then(|s| s.iter().filter(|s| (s.rank == Rank::Header) == f.entering).max_by_key(|s| (s.shown >= WHOLE, s.rank)))
        {
            if to.shown >= WHOLE && to.bounds != f.from.bounds {
                f.to = Some(to.clone());
                f.landed = Some(Instant::now());
            } else {
                self.flight = None;
            }
        }
        let done = self.flight.as_ref().is_some_and(|f| match f.landed {
            Some(t) => t.elapsed() > FLY,
            None => f.asked.elapsed() > WAIT,
        });
        if done {
            self.flight = None;
        }
        if self.flight.is_some() {
            window.request_animation_frame();
        }
    }

    fn hidden(&self, key: &str, rank: Rank) -> bool {
        self.flight.as_ref().is_some_and(|f| {
            f.key.as_ref() == key
                && match &f.to {
                    Some(t) => t.rank == rank,
                    None => f.entering && rank == Rank::Header,
                }
        })
    }

    pub(super) fn overlay(&self) -> Option<AnyElement> {
        let f = self.flight.as_ref()?;
        let from = f.from.clone();
        let Some(to) = f.to.clone() else {
            let b = from.bounds;
            return Some(div().absolute().left(b.origin.x).top(b.origin.y).child(art(from.image, b.size.width, px(from.radius))).into_any_element());
        };
        let image = to.image.clone().or(from.image.clone());
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .with_spring(("hero", f.seq), gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(px(1.)).from(px(0.)), move |el, t| {
                    let t = unpx(t);
                    let lerp = |a: Pixels, b: Pixels| a + (b - a) * t;
                    let size = lerp(from.bounds.size.width, to.bounds.size.width);
                    el.child(
                        div()
                            .absolute()
                            .left(lerp(from.bounds.origin.x, to.bounds.origin.x))
                            .top(lerp(from.bounds.origin.y, to.bounds.origin.y))
                            .child(art(image, size, px(from.radius + (to.radius - from.radius) * t))),
                    )
                })
                .into_any_element(),
        )
    }
}

impl Shell {
    pub(super) fn hero(&self, key: impl Into<SharedString>, rank: Rank, image: Option<Arc<Image>>, size: f32, radius: f32) -> AnyElement {
        let key = key.into();
        let now = self.heroes.now.clone();
        let hidden = self.heroes.hidden(&key, rank);
        let spot_image = image.clone();
        div()
            .relative()
            .flex_none()
            .when(hidden, |d| d.opacity(0.))
            .child(art(image, px(size), px(radius)))
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        let shown = shown(bounds, window.content_mask().bounds);
                        now.borrow_mut().entry(key).or_default().push(Spot { bounds, image: spot_image, radius, rank, shown });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_routes_key_by_their_uri() {
        assert_eq!(key_of(&Route::Album("a1".into())).as_deref(), Some("spotify:album:a1"));
        assert_eq!(key_of(&Route::Home), None);
    }

    #[test]
    fn clipped_covers_do_not_fly() {
        let b = |x: f32, y: f32| Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(100.), px(100.)));
        let mask = b(0., 0.);
        assert_eq!(shown(b(0., 0.), mask), 1.);
        assert_eq!(shown(b(0., 50.), mask), 0.5);
        assert_eq!(shown(b(0., 200.), mask), 0.);
        let spot = |y: f32, rank| Spot { bounds: b(0., y), image: None, radius: 0., rank, shown: shown(b(0., y), mask) };
        let spots = [spot(80., Rank::Header), spot(0., Rank::Card)];
        assert!(best(&spots, Some(gpui::point(px(50.), px(90.)))).is_some_and(|s| s.rank == Rank::Card));
        assert!(best(&spots, None).is_some_and(|s| s.rank == Rank::Card));
        assert!(best(&spots[..1], None).is_none());
    }
}
