use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use gpui::{Bounds, Corners, Path, PathBuilder, Pixels, Point, RenderImage, Rgba, Window, point, size};

use super::theme;

pub(super) const TURN_SECONDS: f32 = 1.8;
const FAR: f32 = 13.4;
const TILTS: (f32, f32) = (0.7, 1.02);
const DECK_X: f32 = 2.42;
const DECK_HALF: (f32, f32) = (1.72, 1.36);
const DISC: (f32, f32) = (-0.3, 0.);
const PLATTER: f32 = 1.2;
const PLATTER_H: f32 = 0.16;
const BODY_H: f32 = 0.34;
const ROOM: f32 = 1.13;
const MIXER_X: f32 = 0.6;
const MIXER_H: f32 = 0.12;
const FADER: (f32, f32) = (0.38, -0.98);
const START: (f32, f32) = (-1.47, -1.14);
const PITCH_X: f32 = 1.48;
const PITCH_Z: (f32, f32) = (-1.08, -0.16);
const KNOB: (f32, f32) = (0.3, 0.94);
const KNOB_R: f32 = 0.17;
const SWEEP: f32 = PI * 0.75;
const LABEL: f32 = 0.5;
const LEDS: usize = 11;
const DOTS: f32 = 60.;
const COVER: f32 = 0.5 / LABEL;
const SHARPEST: f32 = 560.;

fn mixed(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |a: f32, b: f32| a + (b - a) * t;
    Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Camera {
    middle: (f32, f32),
    zoom: f32,
    sin: f32,
    cos: f32,
}

impl Camera {
    fn tilted(tilt: f32) -> Self {
        let (sin, cos) = tilt.sin_cos();
        Self { middle: (0., 0.), zoom: 1., sin, cos }
    }

    fn unit(&self) -> f32 {
        self.zoom / FAR
    }

    fn flat(&self, [x, y, z]: [f32; 3]) -> (f32, f32) {
        let depth = FAR + z * self.cos - y * self.sin;
        (x / depth, -(y * self.cos + z * self.sin) / depth)
    }

    fn spread(&self) -> (f32, f32, f32) {
        let side = DECK_X + DECK_HALF.0;
        let far = self.flat([side, 0.2, DECK_HALF.1]);
        let near = self.flat([side, -BODY_H, -DECK_HALF.1]);
        (far.0.max(near.0), far.1, near.1)
    }

    pub(super) fn fit(b: Bounds<Pixels>) -> Self {
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        let zoom = |c: &Self| {
            let (wide, top, low) = c.spread();
            (w / 2. / wide).min(h / (low - top)) * 0.97
        };
        let tilts = (0..=16).map(|i| Self::tilted(TILTS.0 + (TILTS.1 - TILTS.0) * i as f32 / 16.));
        let best = tilts.max_by(|a, b| (zoom(a) * (1. + a.sin * 0.4)).total_cmp(&(zoom(b) * (1. + b.sin * 0.4)))).unwrap_or(Self::tilted(TILTS.0));
        let (zoom, (_, top, low)) = (zoom(&best), best.spread());
        Self { middle: (f32::from(b.origin.x) + w / 2., f32::from(b.origin.y) + h / 2. - (top + low) / 2. * zoom), zoom, ..best }
    }

    fn at(&self, p: [f32; 3]) -> Point<Pixels> {
        let (x, y) = self.flat(p);
        point(gpui::px(self.middle.0 + x * self.zoom), gpui::px(self.middle.1 + y * self.zoom))
    }

    fn ground(&self, at: (f32, f32), height: f32) -> (f32, f32) {
        let (x, y) = ((at.0 - self.middle.0) / self.zoom, (at.1 - self.middle.1) / self.zoom);
        let ray = [x, -y * self.cos - self.sin, self.cos - y * self.sin];
        let (eye_y, eye_z) = (FAR * self.sin, -FAR * self.cos);
        let t = (height - eye_y) / ray[1];
        (ray[0] * t, eye_z + ray[2] * t)
    }

    fn on_disc(&self, deck: usize, at: (f32, f32), height: f32) -> (f32, f32) {
        let (x, z) = self.ground(at, height);
        let (cx, cz) = middle_of(deck);
        ((x - cx) / PLATTER, (z - cz) / PLATTER)
    }

    fn on_deck(&self, deck: usize, at: Point<Pixels>, height: f32) -> (f32, f32) {
        let (x, z) = self.ground((at.x.into(), at.y.into()), height);
        (x - deck_x(deck), z)
    }

    pub(super) fn part(&self, at: Point<Pixels>) -> Option<Part> {
        if self.fader(at).1 {
            return Some(Part::Fader);
        }
        (0..2).find_map(|deck| {
            let (x, z) = self.on_deck(deck, at, 0.05);
            if (x - START.0).abs() < 0.2 && (z - START.1).abs() < 0.17 {
                return Some(Part::Start(deck));
            }
            if (x - PITCH_X).abs() < 0.2 && z > PITCH_Z.0 - 0.12 && z < PITCH_Z.1 + 0.12 {
                return Some(Part::Pitch(deck));
            }
            let (x, z) = self.ground((at.x.into(), at.y.into()), MIXER_H + 0.1);
            if (x - knob_x(deck)).hypot(z - KNOB.1) < KNOB_R * 1.5 {
                return Some(Part::Knob(deck));
            }
            let (x, z) = self.on_disc(deck, (at.x.into(), at.y.into()), PLATTER_H);
            (x.hypot(z) < ROOM).then(|| Part::Record(deck, z.atan2(x)))
        })
    }

    pub(super) fn pitch(&self, deck: usize, at: Point<Pixels>) -> f32 {
        let (_, z) = self.on_deck(deck, at, 0.05);
        ((z - PITCH_Z.0) / (PITCH_Z.1 - PITCH_Z.0) * 2. - 1.).clamp(-1., 1.)
    }

    pub(super) fn angle(&self, deck: usize, at: Point<Pixels>) -> f32 {
        let (x, z) = self.on_disc(deck, (at.x.into(), at.y.into()), PLATTER_H);
        z.atan2(x)
    }

    pub(super) fn fader(&self, at: Point<Pixels>) -> (f32, bool) {
        let (x, z) = self.ground((at.x.into(), at.y.into()), MIXER_H + 0.1);
        (((x + FADER.0) / FADER.0 / 2.).clamp(0., 1.), x.abs() < MIXER_X && (z - FADER.1).abs() < 0.3)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Part {
    Record(usize, f32),
    Fader,
    Start(usize),
    Pitch(usize),
    Knob(usize),
}

fn deck_x(deck: usize) -> f32 {
    if deck == 0 { -DECK_X } else { DECK_X }
}

fn knob_x(deck: usize) -> f32 {
    if deck == 0 { -KNOB.0 } else { KNOB.0 }
}

fn middle_of(deck: usize) -> (f32, f32) {
    (deck_x(deck) + DISC.0, DISC.1)
}

pub(super) struct Cover {
    whole: image::RgbaImage,
    fitted: image::RgbaImage,
}

impl Cover {
    pub(super) fn new(bytes: &[u8]) -> Option<Self> {
        let whole = image::load_from_memory(bytes).ok()?.to_rgba8();
        Some(Self { fitted: whole.clone(), whole })
    }

    fn fit(&mut self, across: u32) {
        let across = across.clamp(2, self.whole.width().max(2));
        self.fitted = image::imageops::resize(&self.whole, across, across, image::imageops::FilterType::Triangle);
    }

    fn at(&self, u: f32, v: f32) -> [f32; 3] {
        let edge = self.fitted.width() as f32;
        let (x, y) = ((u * edge - 0.5).clamp(0., edge - 1.001), (v * edge - 0.5).clamp(0., edge - 1.001));
        let (i, j) = (x as usize, y as usize);
        let (s, t) = (x - i as f32, y - j as f32);
        let (raw, row) = (self.fitted.as_raw(), self.fitted.width() as usize * 4);
        let base = j * row + i * 4;
        let (Some(a), Some(b)) = (raw.get(base..base + 8), raw.get(base + row..base + row + 8)) else { return [0.; 3] };
        std::array::from_fn(|c| {
            let far = |p: &[u8]| f32::from(p[c]) + (f32::from(p[c + 4]) - f32::from(p[c])) * s;
            let (a, b) = (far(a), far(b));
            a + (b - a) * t
        })
    }
}

struct Print {
    at: usize,
    x: f32,
    z: f32,
    keep: f32,
    add: f32,
    bare: f32,
}

struct Dot {
    at: usize,
    turn: f32,
    long: f32,
    soft: f32,
    lit: f32,
    dark: f32,
}

#[derive(Default)]
pub(super) struct Disc {
    pub(super) uri: Option<String>,
    pub(super) cover: Option<Cover>,
    pub(super) shown: f32,
    prints: Vec<Print>,
    dots: Vec<Dot>,
    still: Vec<u8>,
    laid: Option<(Bounds<Pixels>, f32)>,
    drawn: Option<(f32, [f32; 3], f32)>,
    wide: usize,
    across: u32,
    area: Bounds<Pixels>,
    last: Option<Arc<RenderImage>>,
}

fn over(edge: f32, r: f32, soft: f32) -> f32 {
    ((r - edge) / soft + 0.5).clamp(0., 1.)
}

fn grey(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

const VINYL: f32 = 0.042;
const PAPER: f32 = 0.17;
const METAL: f32 = 0.3;
const HUB: f32 = 0.72;
const EDGE: f32 = 0.16;

impl Disc {
    pub(super) fn dress(&mut self, cover: Option<Cover>) {
        (self.cover, self.shown, self.drawn) = (cover, 0., None);
        self.fit_cover();
    }

    fn fit_cover(&mut self) {
        if let Some(cover) = &mut self.cover {
            cover.fit(self.across);
        }
    }

    fn lay(&mut self, deck: usize, bounds: Bounds<Pixels>, scale: f32) {
        if self.laid == Some((bounds, scale)) {
            return;
        }
        let camera = Camera::fit(bounds);
        let (cx, cz) = middle_of(deck);
        let reach = PLATTER * ROOM;
        let corners = [PLATTER_H, 0.].into_iter().flat_map(|y| (0..48).map(move |i| (y, i as f32 / 48. * TAU)));
        let (mut low, mut high) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for (y, a) in corners {
            let p = camera.at([cx + a.cos() * reach, y, cz + a.sin() * reach]);
            let (x, y) = (f32::from(p.x), f32::from(p.y));
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let (w, h) = (high.0 - low.0 + 4., high.1 - low.1 + 4.);
        let dense = scale.min(SHARPEST / w).max(0.25);
        self.wide = (w * dense) as usize;
        let tall = (h * dense) as usize;
        self.area = Bounds::new(point(gpui::px(low.0 - 2.), gpui::px(low.1 - 2.)), size(gpui::px(w), gpui::px(h)));
        let radius = camera.unit() * dense * PLATTER;
        let soft = 1.6 / radius;
        self.across = (radius * 2. / COVER) as u32;
        (self.prints, self.dots) = (Vec::new(), Vec::new());
        self.still = vec![0; self.wide * tall * 4];
        for j in 0..tall {
            for i in 0..self.wide {
                let at = (low.0 - 2. + (i as f32 + 0.5) / dense, low.1 - 2. + (j as f32 + 0.5) / dense);
                let (x, z) = camera.on_disc(deck, at, PLATTER_H);
                let (lx, lz) = camera.on_disc(deck, at, 0.);
                let (r, lower) = (x.hypot(z), lx.hypot(lz));
                let top = 1. - over(ROOM, r, soft);
                let below = 1. - over(ROOM, lower, soft);
                let solid = top.max(below);
                if solid > 0. {
                    self.spot((j * self.wide + i) * 4, if top < 0.5 { (lx, lz, lower, true) } else { (x, z, r, false) }, solid, soft);
                }
            }
        }
        (self.laid, self.drawn) = (Some((bounds, scale)), None);
        self.fit_cover();
    }

    fn spot(&mut self, at: usize, (x, z, r, side): (f32, f32, f32, bool), solid: f32, soft: f32) {
        let turn = z.atan2(x);
        let mut dot = |long: f32, lit: f32, dark: f32| {
            self.dots.push(Dot { at, turn: turn / TAU * DOTS, long: long / 2., soft: soft / r / TAU * DOTS, lit, dark: dark * 255. });
        };
        let bare = if side {
            dot(0.4, 0.35, EDGE);
            EDGE
        } else {
            let hub = 1. - over(0.03, r, soft);
            let paper = 1. - over(LABEL, r, soft);
            let rim = over(1., r, soft);
            let shine = (turn - 0.95).cos().abs().powi(18) * 0.2 + (turn + 0.35).cos().abs().powi(50) * 0.12;
            let cut = if [0.62, 0.74, 0.87].iter().any(|g| (r - g).abs() < 0.006) { 0.35 } else { 1. };
            let smooth = 1. - over(0.56, r, soft) + over(0.965, r, soft);
            let groove = 1. + (r * 420.).sin() * 0.3 * (1. - smooth.min(1.));
            let lip = (1. - over(0.008, (r - 0.985).abs(), soft)) * 0.1;
            let vinyl = (VINYL + shine * cut) * groove + lip;
            let sheen = shine * 0.18;
            let finish = |v: f32| grey(v, HUB, hub);
            let bare = grey(grey(vinyl, finish(PAPER + sheen), paper), METAL + shine * 0.5, rim);
            let inside = 1. - over(0.021, (r - 1.065).abs(), soft);
            if inside > 0. {
                dot(0.45, inside, bare);
            }
            if paper > 0. {
                let keep = paper * (1. - hub);
                self.prints.push(Print { at, x: x * COVER, z: z * COVER, keep, add: (grey(vinyl, finish(sheen), paper)) * 255., bare: bare * 255. });
            }
            bare
        };
        let v = (bare * 255.) as u8;
        self.still[at..at + 4].copy_from_slice(&[v, v, v, (solid * 255.) as u8]);
    }

    fn picture(&self, turned: f32, lit: [f32; 3]) -> Vec<u8> {
        let mut raw = self.still.clone();
        if let Some(cover) = self.cover.as_ref().filter(|_| self.shown > 0.) {
            let (sin, cos) = (turned * TAU).sin_cos();
            let on = self.shown;
            for p in &self.prints {
                let art = cover.at(0.5 + p.x * cos - p.z * sin, 0.5 - p.x * sin - p.z * cos);
                let base = p.bare + (p.add - p.bare) * on;
                let out = &mut raw[p.at..p.at + 3];
                for (o, a) in out.iter_mut().zip([art[2], art[1], art[0]]) {
                    *o = (base + a * p.keep * on) as u8;
                }
            }
        }
        let lit = [lit[2] * 255., lit[1] * 255., lit[0] * 255.];
        let ahead = turned.rem_euclid(1.) * DOTS;
        for d in &self.dots {
            let along = (d.turn + ahead + DOTS).fract();
            let on = ((d.long - (along - d.long).abs()) / d.soft + 0.5).clamp(0., 1.) * d.lit;
            for (o, l) in raw[d.at..d.at + 3].iter_mut().zip(lit) {
                *o = (d.dark + (l - d.dark) * on) as u8;
            }
        }
        raw
    }

    fn paint(&mut self, turned: f32, lit: Rgba, window: &mut Window) {
        let look = (turned, [lit.r, lit.g, lit.b], self.shown);
        if self.drawn != Some(look) {
            let tall = self.still.len() / 4 / self.wide.max(1);
            let Some(pixels) = image::RgbaImage::from_raw(self.wide as u32, tall as u32, self.picture(turned, look.1)) else { return };
            if let Some(old) = self.last.replace(Arc::new(RenderImage::new([image::Frame::new(pixels)]))) {
                let _ = window.drop_image(old);
            }
            self.drawn = Some(look);
        }
        if let Some(picture) = &self.last {
            let _ = window.paint_image(self.area, self.area, Corners::default(), picture.clone(), 0, false);
        }
    }

    pub(super) fn release(&mut self, window: &mut Window) {
        if let Some(old) = self.last.take() {
            let _ = window.drop_image(old);
        }
        *self = Self::default();
    }
}

#[derive(Default)]
struct Ink(Vec<(Path, Rgba)>);

impl Ink {
    fn paint(&self, window: &mut Window) {
        for (path, color) in &self.0 {
            window.paint_path(path.clone(), *color);
        }
    }
}

#[derive(Default)]
pub(super) struct Set {
    still: Option<(Bounds<Pixels>, Ink)>,
    moved: Option<(Bounds<Pixels>, Pose, Ink)>,
}

fn shape(points: impl IntoIterator<Item = Point<Pixels>>, color: Rgba, ink: &mut Ink) {
    let mut path = PathBuilder::fill();
    for (i, p) in points.into_iter().enumerate() {
        if i == 0 { path.move_to(p) } else { path.line_to(p) }
    }
    path.close();
    if let Ok(path) = path.build() {
        ink.0.push((path, color));
    }
}

fn rounded(x: (f32, f32), z: (f32, f32), r: f32) -> impl Iterator<Item = (f32, f32)> {
    let corners = [(x.1 - r, z.1 - r, 0.), (x.0 + r, z.1 - r, PI / 2.), (x.0 + r, z.0 + r, PI), (x.1 - r, z.0 + r, PI * 1.5)];
    corners.into_iter().flat_map(move |(cx, cz, from)| {
        (0..=6).map(move |i| {
            let a = from + i as f32 / 6. * PI / 2.;
            (cx + a.cos() * r, cz + a.sin() * r)
        })
    })
}

fn slab(camera: &Camera, x: (f32, f32), z: (f32, f32), y: (f32, f32), r: f32, color: (Rgba, Rgba), ink: &mut Ink) {
    shape(rounded(x, z, r).map(|(x, z)| camera.at([x, y.0, z])), color.1, ink);
    shape([(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)].map(|(px, y)| camera.at([px, y, z.0 + r])), color.1, ink);
    shape(rounded(x, z, r).map(|(x, z)| camera.at([x, y.1, z])), color.0, ink);
}

fn round(camera: &Camera, x: f32, y: f32, z: f32, r: f32, color: Rgba, ink: &mut Ink) {
    shape((0..28).map(|i| i as f32 / 28. * TAU).map(|a| camera.at([x + a.cos() * r, y, z + a.sin() * r])), color, ink);
}

fn rod(camera: &Camera, points: &[[f32; 3]], width: f32, color: Rgba, ink: &mut Ink) {
    let mut path = PathBuilder::stroke(gpui::px(width * camera.unit()));
    for (i, p) in points.iter().enumerate() {
        if i == 0 { path.move_to(camera.at(*p)) } else { path.line_to(camera.at(*p)) }
    }
    if let Ok(path) = path.build() {
        ink.0.push((path, color));
    }
}

fn cylinder(camera: &Camera, x: f32, y: (f32, f32), z: f32, r: f32, color: (Rgba, Rgba), ink: &mut Ink) {
    round(camera, x, y.0, z, r, color.1, ink);
    shape([(-r, y.0), (r, y.0), (r, y.1), (-r, y.1)].map(|(dx, y)| camera.at([x + dx, y, z])), color.1, ink);
    round(camera, x, y.1, z, r, color.0, ink);
}

fn plate(camera: &Camera, x: (f32, f32), z: (f32, f32), y: f32, color: Rgba, ink: &mut Ink) {
    shape([(x.0, z.0), (x.1, z.0), (x.1, z.1), (x.0, z.1)].map(|(x, z)| camera.at([x, y, z])), color, ink);
}

fn body(camera: &Camera, x: (f32, f32), top: f32, ink: &mut Ink) {
    let z = (-DECK_HALF.1, DECK_HALF.1);
    for i in 1..=4 {
        let out = i as f32 * 0.035;
        shape(rounded((x.0 - out, x.1 + out), (z.0 - out, z.1 + out), 0.16 + out).map(|(x, z)| camera.at([x, -BODY_H, z])), gpui::rgba(0x00000030), ink);
    }
    slab(camera, x, z, (-BODY_H, top - 0.07), 0.14, (gpui::rgb(0x3d3d3d), gpui::rgb(0x161616)), ink);
    slab(camera, x, z, (top - 0.055, top), 0.14, (gpui::rgb(0x2b2b2b), gpui::rgb(0x242424)), ink);
    let inner = rounded((x.0 + 0.02, x.1 - 0.02), (z.0 + 0.02, z.1 - 0.02), 0.13);
    let rim: Vec<_> = inner.map(|(x, z)| [x, top, z]).collect();
    rod(camera, &[&rim[..], &rim[..1]].concat(), 0.012, gpui::rgba(0xffffff24), ink);
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Pose {
    pub(super) arm: [f32; 2],
    pub(super) playing: [bool; 2],
    pub(super) speed: [f32; 2],
    pub(super) filter: [f32; 2],
    pub(super) fade: f32,
}

pub(super) struct Look {
    pub(super) turned: [f32; 2],
    pub(super) heard: [f32; 2],
    pub(super) level: [f32; 2],
    pub(super) pose: Pose,
}

pub(super) fn paint(bounds: Bounds<Pixels>, look: &Look, discs: &mut [Disc; 2], set: &mut Set, window: &mut Window) {
    let camera = Camera::fit(bounds);
    if set.still.as_ref().is_none_or(|(b, _)| *b != bounds) {
        let mut ink = Ink::default();
        ground(&camera, &mut ink);
        set.still = Some((bounds, ink));
    }
    if set.moved.as_ref().is_none_or(|(b, pose, _)| *b != bounds || *pose != look.pose) {
        let mut ink = Ink::default();
        fittings(&camera, &look.pose, &mut ink);
        set.moved = Some((bounds, look.pose, ink));
    }
    let (mut stickers, mut lights) = (Ink::default(), Ink::default());
    set.still.iter().for_each(|(_, ink)| ink.paint(window));
    for (deck, disc) in discs.iter_mut().enumerate() {
        disc.lay(deck, bounds, window.scale_factor());
        disc.paint(look.turned[deck], mixed(theme::text_3(), theme::accent(), look.heard[deck]), window);
        sticker(&camera, middle_of(deck), look.turned[deck], &mut stickers);
        meter(&camera, deck, look, &mut lights);
    }
    stickers.paint(window);
    set.moved.iter().for_each(|(_, _, ink)| ink.paint(window));
    lights.paint(window);
}

fn ground(camera: &Camera, ink: &mut Ink) {
    for deck in 0..2 {
        let middle = deck_x(deck);
        body(camera, (middle - DECK_HALF.0, middle + DECK_HALF.0), 0., ink);
        let (cx, cz) = middle_of(deck);
        for grow in [0.05, 0.09] {
            round(camera, cx + 0.02, 0.001, cz - 0.03, PLATTER * ROOM + grow, gpui::rgba(0x00000048), ink);
        }
    }
    body(camera, (-MIXER_X, MIXER_X), MIXER_H, ink);
    for x in [0, 1].map(knob_x) {
        plate(camera, (x - 0.13, x + 0.13), (-0.62, 0.56), MIXER_H + 0.001, gpui::rgb(0x0f0f0f), ink);
        for i in 0..LEDS {
            led(camera, x, i, gpui::rgb(0x292929), ink);
        }
    }
    plate(camera, (-FADER.0 - 0.1, FADER.0 + 0.1), (FADER.1 - 0.03, FADER.1 + 0.03), MIXER_H + 0.001, gpui::rgb(0x0c0c0c), ink);
    for i in 0..=8 {
        let x = (i as f32 / 4. - 1.) * FADER.0;
        let long = if i % 4 == 0 { 0.09 } else { 0.05 };
        plate(camera, (x - 0.006, x + 0.006), (FADER.1 + 0.13, FADER.1 + 0.13 + long), MIXER_H + 0.001, gpui::rgb(0x6f6f6f), ink);
    }
}

fn fittings(camera: &Camera, pose: &Pose, ink: &mut Ink) {
    for deck in 0..2 {
        let middle = deck_x(deck);
        start(camera, middle, pose.playing[deck], ink);
        pitch(camera, middle, pose.speed[deck], ink);
        arm(camera, middle, pose.arm[deck], ink);
        knob(camera, knob_x(deck), pose.filter[deck], ink);
    }
    let high = MIXER_H + 0.15;
    let x = (pose.fade * 2. - 1.) * FADER.0;
    slab(camera, (x - 0.085, x + 0.085), (FADER.1 - 0.16, FADER.1 + 0.16), (MIXER_H, high), 0.03, (gpui::rgb(0xe6e6e6), gpui::rgb(0x858585)), ink);
    plate(camera, (x - 0.012, x + 0.012), (FADER.1 - 0.16, FADER.1 + 0.16), high + 0.001, theme::base(), ink);
}

fn led(camera: &Camera, x: f32, i: usize, color: Rgba, ink: &mut Ink) {
    let z = -0.555 + i as f32 * 0.105;
    plate(camera, (x - 0.095, x + 0.095), (z - 0.036, z + 0.036), MIXER_H + 0.002, color, ink);
}

fn meter(camera: &Camera, deck: usize, look: &Look, ink: &mut Ink) {
    let lit = ((20. * (look.level[deck] + 1e-4).log10() + 36.) / 36. * LEDS as f32).clamp(0., LEDS as f32);
    for i in 0..lit.ceil() as usize {
        let full = if i + 1 == LEDS { theme::text() } else { mixed(theme::text_3(), theme::accent(), look.heard[deck]) };
        led(camera, knob_x(deck), i, Rgba { a: (lit - i as f32).min(1.), ..full }, ink);
    }
}

fn sticker(camera: &Camera, (cx, cz): (f32, f32), turned: f32, ink: &mut Ink) {
    let a = PI * 0.75 - turned * TAU;
    let (ux, uz) = (a.cos(), a.sin());
    let corner = |r: f32, w: f32| camera.at([cx + (ux * r - uz * w) * PLATTER, PLATTER_H, cz + (uz * r + ux * w) * PLATTER]);
    shape([corner(0.78, -0.016), corner(0.94, -0.016), corner(0.94, 0.016), corner(0.78, 0.016)], theme::text(), ink);
}

fn start(camera: &Camera, middle: f32, playing: bool, ink: &mut Ink) {
    let (x, z) = (middle + START.0, START.1);
    let (top, side) = if playing { (theme::accent(), gpui::rgb(0x128a3c)) } else { (gpui::rgb(0x8d8d8d), gpui::rgb(0x4a4a4a)) };
    slab(camera, (x - 0.15, x + 0.15), (z - 0.12, z + 0.12), (0., 0.06), 0.04, (top, side), ink);
    if playing {
        for dx in [-0.035, 0.035] {
            plate(camera, (x + dx - 0.015, x + dx + 0.015), (z - 0.05, z + 0.05), 0.06, theme::base(), ink);
        }
    } else {
        shape([(-0.04, -0.055), (0.055, 0.), (-0.04, 0.055)].map(|(dx, dz)| camera.at([x + dx, 0.06, z + dz])), theme::base(), ink);
    }
}

fn pitch(camera: &Camera, middle: f32, speed: f32, ink: &mut Ink) {
    let x = middle + PITCH_X;
    let at = |v: f32| PITCH_Z.0 + (v + 1.) / 2. * (PITCH_Z.1 - PITCH_Z.0);
    plate(camera, (x - 0.025, x + 0.025), (PITCH_Z.0 - 0.05, PITCH_Z.1 + 0.05), 0.001, gpui::rgb(0x0c0c0c), ink);
    for i in -4..=4 {
        let (z, long) = (at(i as f32 / 4.), if i == 0 { 0.09 } else { 0.05 });
        let color = if i == 0 && speed == 0. { theme::accent() } else { gpui::rgb(0x6f6f6f) };
        plate(camera, (x - 0.08 - long, x - 0.08), (z - 0.006, z + 0.006), 0.001, color, ink);
    }
    let z = at(speed);
    slab(camera, (x - 0.1, x + 0.1), (z - 0.065, z + 0.065), (0., 0.11), 0.03, (gpui::rgb(0xd4d4d4), gpui::rgb(0x7a7a7a)), ink);
    plate(camera, (x - 0.1, x + 0.1), (z - 0.01, z + 0.01), 0.11, theme::base(), ink);
}

fn arm(camera: &Camera, middle: f32, on: f32, ink: &mut Ink) {
    const LONG: f32 = 1.62;
    let (x, z) = (middle + 1.36, 0.92);
    let angle = -PI / 2. - 0.16 - on * 0.34;
    let (ux, uz) = (angle.cos(), angle.sin());
    let height = |d: f32| PLATTER_H + 0.24 - 0.12 * on * (d / LONG).max(0.);
    let along = |d: f32, bend: f32, up: f32| [x + ux * d - uz * bend, height(d) + up, z + uz * d + ux * bend];
    let curve = |up: f32| -> Vec<[f32; 3]> {
        (0..=22)
            .map(|i| {
                let t = i as f32 / 22.;
                let bend = ((t - 0.3) / 0.7).clamp(0., 1.);
                along(t * LONG * 0.86, (bend * TAU).sin() * -0.075, up)
            })
            .collect()
    };
    let (silver, dark) = (gpui::rgb(0xc4c4c4), gpui::rgb(0x1b1b1b));
    cylinder(camera, x, (0., 0.05), z, 0.29, (gpui::rgb(0x3a3a3a), gpui::rgb(0x1d1d1d)), ink);
    cylinder(camera, x, (0.05, 0.2), z, 0.17, (gpui::rgb(0x565656), gpui::rgb(0x303030)), ink);
    let shade: Vec<_> = curve(0.).into_iter().map(|[x, y, z]| [x + 0.05, PLATTER_H + 0.002, z - (y - PLATTER_H) * 0.5]).collect();
    rod(camera, &shade, 0.07, gpui::rgba(0x00000070), ink);
    rod(camera, &[along(-0.4, 0., 0.), along(-0.12, 0., 0.)], 0.07, silver, ink);
    rod(camera, &[along(-0.4, 0., 0.), along(-0.2, 0., 0.)], 0.22, gpui::rgb(0x5a5a5a), ink);
    rod(camera, &[along(-0.4, 0., 0.05), along(-0.2, 0., 0.05)], 0.1, gpui::rgb(0x858585), ink);
    rod(camera, &[along(-0.24, 0., 0.), along(-0.2, 0., 0.)], 0.23, gpui::rgb(0xa8a8a8), ink);
    rod(camera, &curve(0.), 0.062, gpui::rgb(0x7d7d7d), ink);
    rod(camera, &curve(0.012), 0.032, gpui::rgb(0xeeeeee), ink);
    let (neck, tip) = (LONG * 0.84, LONG);
    let head = |d: f32, w: f32, up: f32| camera.at(along(d, w - (d - neck) * 0.3, up));
    shape([head(neck, -0.055, -0.05), head(tip, -0.075, -0.05), head(tip, 0.075, -0.05), head(neck, 0.055, -0.05)], theme::base(), ink);
    shape([head(neck, -0.055, 0.02), head(tip, -0.075, 0.02), head(tip, 0.075, 0.02), head(neck, 0.055, 0.02)], dark, ink);
    shape([head(tip - 0.05, -0.075, 0.02), head(tip, -0.075, 0.02), head(tip, 0.075, 0.02), head(tip - 0.05, 0.075, 0.02)], silver, ink);
    rod(camera, &[along(tip - 0.09, 0.05, 0.03), along(tip - 0.02, 0.17, 0.05)], 0.022, silver, ink);
    cylinder(camera, x, (0.2, height(0.) + 0.06), z, 0.1, (gpui::rgb(0x9a9a9a), gpui::rgb(0x4d4d4d)), ink);
}

fn knob(camera: &Camera, x: f32, turn: f32, ink: &mut Ink) {
    let (z, low, high) = (KNOB.1, MIXER_H, MIXER_H + 0.17);
    let spot = |v: f32, r: f32, y: f32| {
        let a = PI / 2. - v * SWEEP;
        [x + a.cos() * r, y, z + a.sin() * r]
    };
    let arc = |from: f32, to: f32| (0..=20).map(|i| spot(from + (to - from) * i as f32 / 20., KNOB_R + 0.075, low + 0.001)).collect::<Vec<_>>();
    rod(camera, &arc(-1., 1.), 0.028, gpui::rgb(0x4a4a4a), ink);
    if turn != 0. {
        rod(camera, &arc(0., turn), 0.034, theme::accent(), ink);
    }
    cylinder(camera, x, (low, high), z, KNOB_R, (gpui::rgb(0x4b4b4b), gpui::rgb(0x111111)), ink);
    round(camera, x, high + 0.001, z, KNOB_R * 0.8, gpui::rgb(0x393939), ink);
    rod(camera, &[spot(turn, KNOB_R * 0.25, high + 0.002), spot(turn, KNOB_R * 0.92, high + 0.002)], 0.03, theme::text(), ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(gpui::px(80.), gpui::px(120.)), size(gpui::px(w), gpui::px(h)))
    }

    #[test]
    fn the_scene_fits_every_shape_of_window() {
        for (w, h) in [(1050., 160.), (1050., 330.), (620., 400.), (2300., 900.)] {
            let b = stage(w, h);
            let c = Camera::fit(b);
            for (x, y, z) in [(-1., 0.2, 1.), (1., 0.2, 1.), (-1., -BODY_H, -1.), (1., -BODY_H, -1.)] {
                let p = c.at([x * (DECK_X + DECK_HALF.0), y, z * DECK_HALF.1]);
                assert!(b.contains(&p), "{w}x{h}: {p:?}");
            }
        }
    }

    #[test]
    fn the_mouse_finds_the_records_and_the_fader() {
        let c = Camera::fit(stage(1050., 300.));
        for deck in 0..2 {
            let (x, z) = middle_of(deck);
            let right = c.at([x + 0.6, PLATTER_H, z]);
            let back = c.at([x, PLATTER_H, z + 0.6]);
            let angle = |at| if let Some(Part::Record(d, a)) = c.part(at) { (d, a) } else { panic!("not on a record") };
            assert!(angle(right).0 == deck && angle(right).1.abs() < 1e-3);
            assert!((angle(back).1 - PI / 2.).abs() < 1e-3);
            let side = deck_x(deck);
            assert_eq!(c.part(c.at([side + START.0, 0.05, START.1])), Some(Part::Start(deck)));
            for (z, want) in [(PITCH_Z.0, -1.), ((PITCH_Z.0 + PITCH_Z.1) / 2., 0.), (PITCH_Z.1, 1.)] {
                let at = c.at([side + PITCH_X, 0.05, z]);
                assert_eq!(c.part(at), Some(Part::Pitch(deck)));
                assert!((c.pitch(deck, at) - want).abs() < 1e-3);
            }
            assert_eq!(c.part(c.at([knob_x(deck), MIXER_H + 0.1, KNOB.1])), Some(Part::Knob(deck)));
        }
        for (x, want) in [(-FADER.0, 0.), (0., 0.5), (FADER.0, 1.)] {
            let (at, near) = c.fader(c.at([x, MIXER_H + 0.1, FADER.1]));
            assert!(near && (at - want).abs() < 1e-3);
        }
        assert!(!c.fader(c.at([0., MIXER_H + 0.1, 0.4])).1);
    }

    #[test]
    fn a_record_shows_its_cover_turned_and_its_dots_lit() {
        let whole = image::RgbaImage::from_fn(300, 300, |x, _| image::Rgba(if x < 150 { [200, 0, 0, 255] } else { [0, 0, 200, 255] }));
        let mut disc = Disc::default();
        disc.lay(0, stage(1050., 330.), 1.);
        disc.dress(Some(Cover { fitted: whole.clone(), whole }));
        let spot = |x: f32, z: f32| {
            let miss = |p: &&Print| (p.x - x * COVER).hypot(p.z - z * COVER);
            disc.prints.iter().min_by(|a, b| miss(a).total_cmp(&miss(b))).unwrap().at
        };
        let (left, right) = (spot(-0.3, 0.), spot(0.3, 0.));
        let lit = [0., 1., 0.];
        assert!(disc.picture(0., lit)[left..left + 3].windows(2).all(|v| v[0] == v[1]), "nothing before the cover arrives");
        disc.shown = 1.;
        let (still, half) = (disc.picture(0., lit), disc.picture(0.5, lit));
        assert!(still[left + 2] > 120 && still[left] < 90 && still[right] > 120);
        assert!(half[left] > 120 && half[right + 2] > 120, "half a turn swaps the sides");
        let green = |raw: &[u8]| raw.chunks(4).filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60).count();
        assert!(green(&still) > 200 && green(&disc.picture(0., [0.1; 3])) == 0);
        let t = std::time::Instant::now();
        let bytes: usize = (0..20).map(|i| disc.picture(i as f32 / 20., lit).len()).sum();
        println!("{} points, {:?} a picture ({bytes})", disc.prints.len(), t.elapsed() / 20);
    }
}
