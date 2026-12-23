use std::sync::atomic::{AtomicU16, Ordering::Relaxed};

use gpui::Pixels;

static PERCENT: AtomicU16 = AtomicU16::new(100);

pub fn set(percent: u16) -> bool {
    PERCENT.swap(percent, Relaxed) != percent
}

pub fn larger<T>(by: f32, build: impl FnOnce() -> T) -> T {
    let was = PERCENT.load(Relaxed);
    PERCENT.store((f32::from(was) * by).round() as u16, Relaxed);
    let built = build();
    PERCENT.store(was, Relaxed);
    built
}

pub fn px(design: f32) -> Pixels {
    scale(design, PERCENT.load(Relaxed))
}

pub fn unpx(screen: Pixels) -> f32 {
    unscale(screen, PERCENT.load(Relaxed))
}

fn scale(design: f32, percent: u16) -> Pixels {
    gpui::px(design * f32::from(percent) / 100.)
}

fn unscale(screen: Pixels, percent: u16) -> f32 {
    f32::from(screen) * 100. / f32::from(percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_scale_and_measurements_come_back() {
        for (percent, shown) in [(90, 45.), (100, 50.), (115, 57.5)] {
            assert_eq!(scale(50., percent), gpui::px(shown));
            assert!((unscale(scale(50., percent), percent) - 50.).abs() < 1e-3);
        }
    }
}
