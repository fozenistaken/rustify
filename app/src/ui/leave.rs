use std::time::Instant;

use gpui::{Div, IntoElement, ParentElement, Pixels, Styled, div, prelude::*};

const SPEED: f32 = 15.;
const MS: f32 = 480.;

pub(super) struct Leaving<T> {
    pub at: usize,
    pub item: T,
    height: Pixels,
    since: Instant,
}

fn left(ms: f32) -> f32 {
    let x = ms / 1000. * SPEED;
    (1. + x) * (-x).exp()
}

impl<T> Leaving<T> {
    fn ms(&self) -> f32 {
        self.since.elapsed().as_secs_f32() * 1000.
    }

    pub fn fold(&self, row: impl IntoElement, gap: Pixels) -> Div {
        let k = left(self.ms());
        div()
            .relative()
            .w_full()
            .flex_none()
            .h(self.height * k)
            .mb(gap * (k - 1.))
            .opacity(k)
            .overflow_hidden()
            .child(row)
            .child(div().absolute().inset_0().occlude())
    }
}

pub(super) struct Leavings<T>(Vec<Leaving<T>>);

impl<T> Default for Leavings<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Leavings<T> {
    pub fn iter(&self) -> impl Iterator<Item = &Leaving<T>> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn at(&self, ix: usize) -> Option<&Leaving<T>> {
        self.0.iter().find(|l| l.at == ix)
    }

    pub fn slot(&self, row: usize) -> usize {
        self.0.iter().fold(row, |ix, l| ix + usize::from(l.at <= ix))
    }

    pub fn row(&self, slot: usize) -> usize {
        slot - self.0.iter().filter(|l| l.at < slot).count()
    }

    pub fn add(&mut self, slot: usize, item: T, height: Pixels) {
        self.0.push(Leaving { at: slot, item, height, since: Instant::now() });
        self.0.sort_by_key(|l| l.at);
    }

    pub fn take_done(&mut self) -> Vec<usize> {
        let done: Vec<usize> = self.0.iter().filter(|l| l.ms() >= MS).map(|l| l.at).rev().collect();
        for &at in &done {
            self.drop_slot(at);
        }
        done
    }

    fn drop_slot(&mut self, at: usize) {
        self.0.retain(|l| l.at != at);
        for l in self.0.iter_mut().filter(|l| l.at > at) {
            l.at -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leaving_row_shrinks_from_full_to_nothing() {
        assert_eq!(left(0.), 1.);
        assert!(left(60.) < left(30.));
        assert!(left(MS) < 0.01);
    }

    #[test]
    fn slots_skip_the_rows_that_are_leaving() {
        let mut l = Leavings::default();
        for row in [1, 1, 0] {
            let slot = l.slot(row);
            l.add(slot, (), gpui::px(10.));
        }
        assert_eq!(l.iter().map(|l| l.at).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!((l.slot(0), l.row(3), l.row(4)), (3, 0, 1));
        l.drop_slot(1);
        assert_eq!(l.iter().map(|l| l.at).collect::<Vec<_>>(), [0, 1]);
        assert_eq!((l.slot(0), l.row(2)), (2, 0));
    }
}
