use std::cell::Cell;
use std::rc::Rc;

use gpui::{AnyElement, Bounds, Context, FontWeight, IntoElement, MouseButton, ParentElement, PathBuilder, Pixels, Point, SharedString, Styled, Window, canvas, div, fill, point, prelude::*, size};

use super::dj_set::{Wave, leaves};
use super::player_bar::{follow_mouse, fraction, measure};
use super::pull::Pull;
use super::pills::{OnPick, pills};
use super::shell::Shell;
use super::zoom::{px, unpx};
use super::{icon, label, theme};
use crate::effects::booth::CUES;
use crate::effects::dsp::Pad;
use crate::effects::script::{Knob, Points, Shape, Style, What, value_at};
use crate::sets::{BEATS, Level, Set, Song};
use crate::state::fmt_time;

const NEAR: f32 = 9.;
const COLUMNS: usize = 320;
const LEAST_LEFT: f32 = 20.;
const SPEED_STEP: f32 = 0.01;
const MARK_H: f32 = 22.;
const WORDS: [(&str, &str); 5] = [
    ("length", "how many beats it takes"),
    ("out, in", "the song that ends, the song that starts"),
    ("volume, high, mid, bass, filter", "pairs of a beat and a value: out volume 0 1  16 0"),
    ("all", "both songs: all echo 0 1  8 0"),
    ("values", "volume 0 to 1, the others -1 to 1"),
];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Tool {
    #[default]
    Start,
    Leave,
    Cue,
    Loop,
    Line(Knob),
}

const TOOLS: [(Tool, &str); 7] = [
    (Tool::Start, "Start"),
    (Tool::Leave, "Leave"),
    (Tool::Cue, "Cues"),
    (Tool::Loop, "Loops"),
    (Tool::Line(Knob::Volume), "Volume"),
    (Tool::Line(Knob::Bass), "Bass"),
    (Tool::Line(Knob::Filter), "Filter"),
];

#[derive(Default)]
pub(super) struct Timeline {
    tool: Tool,
    at: Rc<Cell<Bounds<Pixels>>>,
    holding: Option<usize>,
}

fn level_y(knob: Knob, v: f32) -> f32 {
    let (low, high) = knob.range();
    1. - (v - low) / (high - low)
}

fn put_point(points: &mut Points, at: f32, v: f32) -> usize {
    let i = points.partition_point(|(t, _)| *t < at);
    points.insert(i, (at, v));
    i
}

fn nearest(points: &[(f32, f32)], mut far: impl FnMut((f32, f32)) -> f32) -> Option<usize> {
    points.iter().enumerate().map(|(i, p)| (i, far(*p))).filter(|(_, d)| *d < NEAR).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

impl Shell {
    fn open_song(&self, i: usize, cx: &Context<Self>) -> Option<(u64, Set, Song)> {
        let m = self.model.read(cx);
        let kept = m.sets.get(m.sets.open?)?;
        Some((kept.id, kept.set.clone(), kept.set.songs.get(i)?.clone()))
    }

    fn change_song(&mut self, i: usize, cx: &mut Context<Self>, change: impl FnOnce(&mut Song)) {
        self.model.update(cx, |m, cx| {
            if let Some(id) = m.sets.open {
                m.tweak_set(id, |s| {
                    if let Some(song) = s.songs.get_mut(i) {
                        change(song);
                    }
                });
                if self.timeline.holding.is_none() {
                    m.write_set(id);
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn mix_typed(&mut self, i: usize, text: String, cx: &mut Context<Self>) -> Option<crate::effects::script::Fault> {
        let fault = Shape::read(&text).err();
        self.change_song(i, cx, |s| {
            s.forget_recorded_mix();
            s.text = Some(text);
        });
        fault
    }

    pub(super) fn mix_sheet(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((_, set, song)) = self.open_song(i, cx).filter(|(_, set, _)| i + 1 < set.songs.len()) else {
            return self.pull_head("", Vec::new(), cx).into_any_element();
        };
        let title = format!("{} to {}", song.held.name, set.songs[i + 1].held.name);
        let custom = set.level == Level::Custom;
        let recorded = set.level >= Level::Advanced && song.recorded().is_some();
        let picked = Style::ALL.iter().position(|s| *s == song.style).unwrap_or(0);
        let mut styles: Vec<(SharedString, OnPick)> = Style::ALL
            .into_iter()
            .map(|style| {
                let pick: OnPick = Box::new(cx.listener(move |this, _, _, cx| {
                    this.change_song(i, cx, |s| {
                        s.forget_recorded_mix();
                        (s.style, s.text) = (style, None);
                    })
                }));
                (style.name().into(), pick)
            })
            .collect();
        let own = custom && song.text.is_some();
        if recorded || own {
            styles.push((super::dj_sets::mix_name(&song, set.level).into(), Box::new(|_, _, _| {})));
        }
        let at = if recorded || own { styles.len() - 1 } else { picked };
        let styles = pills("mix-style", styles, at, 6., true, None, window).into_any_element();
        let lengths = (!recorded && !own && song.style != Style::Cut).then(|| {
            let lengths: Vec<(SharedString, OnPick)> = BEATS
                .into_iter()
                .map(|beats| {
                    let pick: OnPick = Box::new(cx.listener(move |this, _, _, cx| this.change_song(i, cx, |s| s.beats = beats)));
                    (format!("{beats} beats").into(), pick)
                })
                .collect();
            let at = BEATS.iter().position(|b| *b == song.beats).unwrap_or(2);
            pills("mix-beats", lengths, at, 6., true, None, window).into_any_element()
        });
        let shape = if custom { song.shape() } else { song.style.shape(song.beats) };
        if custom && !recorded {
            let text = song.text.clone().unwrap_or_else(|| shape.write());
            self.sync_lines(Pull::Mix(i), &text, window, cx);
            let fault = Shape::read(&text).err();
            self.lines.update(cx, |l, _| l.fault = fault);
            let words = super::pull::cheat_sheet(&WORDS);
            let rows = div().flex_none().flex().flex_wrap().gap(px(12.)).child(styles).children(lengths);
            return self.editor(title, Vec::new(), Some(rows), words, cx);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(self.pull_head(title, Vec::new(), cx))
            .child(div().flex_none().child(styles))
            .children(lengths.map(|l| div().flex_none().child(l)))
            .when(!recorded, |d| d.child(shape_graph(shape)))
            .into_any_element()
    }

    pub(super) fn song_sheet(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((_, set, song)) = self.open_song(i, cx) else {
            return self.pull_head("", Vec::new(), cx).into_any_element();
        };
        let wave = self.model.update(cx, |m, _| m.wave_of(&song.held.uri).cloned());
        let beat = wave.as_ref().and_then(|w| w.beat).unwrap_or(0.5);
        let leave = leaves(&song, set.level, wave.as_ref());
        let long = if song.seconds > 0. { song.seconds } else { 180. };
        let whole = song.script.lasts(long, beat);
        let last = i + 1 == set.songs.len();
        let tool = if last && self.timeline.tool == Tool::Leave { Tool::Start } else { self.timeline.tool };
        let shown = || TOOLS.into_iter().filter(|(t, _)| !(last && *t == Tool::Leave));
        let tools: Vec<(SharedString, OnPick)> = shown()
            .map(|(tool, name)| {
                let pick: OnPick = Box::new(cx.listener(move |this, _, _, cx| {
                    this.timeline.tool = tool;
                    cx.notify();
                }));
                (name.into(), pick)
            })
            .collect();
        let at = shown().position(|(t, _)| t == tool).unwrap_or(0);
        let step = |id: &'static str, picture: &'static str, by: f32, cx: &mut Context<Self>| {
            div().id(id).size(px(30.)).flex().items_center().justify_center().rounded_full().cursor_pointer().hover(|s| s.bg(theme::track())).child(icon(picture, 12., theme::text_2())).on_click(cx.listener(
                move |this, _, _, cx| {
                    let (low, high) = Knob::Speed.range();
                    this.change_song(i, cx, |s| s.speed = (((s.speed + by) * 100.).round() / 100.).clamp(low, high));
                },
            ))
        };
        let speed = div()
            .h(px(32.))
            .pl(px(14.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded_full()
            .bg(theme::selected())
            .child(label("Speed", 13., FontWeight::SEMIBOLD, theme::text()))
            .child(step("song-slower", "minus", -SPEED_STEP, cx))
            .child(div().w(px(38.)).flex().justify_center().child(label(format!("{:+.0}%", (song.speed - 1.) * 100.).replace("+0%", "0%"), 13., FontWeight::BOLD, theme::text())))
            .child(step("song-faster", "plus", SPEED_STEP, cx));
        let clear = super::setup::button("song-clear", "Clear", false).self_center().bg(theme::selected()).hover(|s| s.bg(theme::track())).on_click(cx.listener(move |this, _, _, cx| {
            this.change_song(i, cx, |s| {
                *s = Song { seconds: s.seconds, style: s.style, beats: s.beats, text: s.text.take(), ..Song::new(s.held.clone()).unwrap_or_else(|| s.clone()) };
            })
        }));
        let drawn = song.clone();
        let shown_leave = (!last).then_some(leave);
        let board = canvas(|_, _, _| (), move |b, _, window, _| paint_song(b, &drawn, wave.as_ref(), beat, whole, shown_leave, tool, window)).absolute().inset_0();
        let place = |t: f32| gpui::relative((t / whole).clamp(0., 0.94));
        let mark = |t: f32, text: String, strong: bool| {
            div().absolute().left(place(t)).child(label(text, 11., FontWeight::BOLD, if strong { theme::text() } else { theme::text_2() }))
        };
        let marks = div()
            .relative()
            .flex_none()
            .h(px(16.))
            .child(mark(song.from, format!("Start {}", fmt_time(f64::from(song.from) * 1000.)), tool == Tool::Start))
            .children(shown_leave.filter(|l| (l - song.from) / whole > 0.12).map(|l| mark(l, format!("Leave {}", fmt_time(f64::from(l) * 1000.)), tool == Tool::Leave)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.pull_head(song.held.name.clone(), vec![speed.into_any_element(), clear.into_any_element()], cx))
            .child(div().flex_none().child(pills("song-tools", tools, at, 6., true, None, window)))
            .child(marks)
            .child(
                div()
                    .id("song-board")
                    .relative()
                    .flex_1()
                    .min_h(px(60.))
                    .cursor_pointer()
                    .child(measure(&self.timeline.at))
                    .child(board)
                    .child(follow_mouse(cx, move |this: &mut Self, at, released, cx| {
                        if this.timeline.holding.is_some() {
                            this.drag_on_song(i, whole, at, cx);
                            if released {
                                this.timeline.holding = None;
                                this.change_song(i, cx, |_| {});
                            }
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.press_song(i, whole, beat, e.position, false, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.press_song(i, whole, beat, e.position, true, cx))),
            )
            .into_any_element()
    }

    fn press_song(&mut self, i: usize, whole: f32, beat: f32, at: Point<Pixels>, remove: bool, cx: &mut Context<Self>) {
        let b = self.timeline.at.get();
        let t = fraction(b, at) * whole;
        let close = NEAR / unpx(b.size.width).max(1.) * whole;
        let beats = self.model.read(cx).prefs.loop_beats();
        match self.timeline.tool {
            Tool::Start | Tool::Leave if remove => {
                let start = self.timeline.tool == Tool::Start;
                self.change_song(i, cx, |s| if start { s.from = 0. } else { s.leave = None });
            }
            Tool::Start | Tool::Leave => {
                self.timeline.holding = Some(0);
                self.drag_on_song(i, whole, at, cx);
            }
            Tool::Cue => self.change_song(i, cx, |s| {
                let place = s.script.place_at(t, beat);
                match s.cues.iter().position(|c| (c - place).abs() < close) {
                    Some(at) => {
                        s.cues.remove(at);
                    }
                    None if s.cues.len() < CUES && !remove => s.cues.push(place),
                    None => {}
                }
            }),
            Tool::Loop => self.change_song(i, cx, |s| {
                if !s.remove_loop(t, close) && !remove {
                    s.add_loop(t, beats, beat);
                }
            }),
            Tool::Line(knob) => {
                let (w, h) = (unpx(b.size.width), unpx(b.size.height) - MARK_H);
                let (x, y) = (unpx(at.x - b.origin.x), unpx(at.y - b.origin.y) - MARK_H / 2.);
                let far = |(t, v): (f32, f32)| (t / whole * w - x).hypot(level_y(knob, v) * h - y);
                let mut held = None;
                self.change_song(i, cx, |s| {
                    let line = s.script.line(knob);
                    match nearest(line, far) {
                        Some(at) if remove => {
                            line.remove(at);
                            s.script.lines.retain(|(_, p)| !p.is_empty());
                        }
                        Some(at) => held = Some(at),
                        None if remove => {}
                        None => {
                            let (low, high) = knob.range();
                            held = Some(put_point(line, t, (high - (y / h).clamp(0., 1.) * (high - low)).clamp(low, high)));
                        }
                    }
                });
                self.timeline.holding = held;
            }
        }
    }

    fn drag_on_song(&mut self, i: usize, whole: f32, at: Point<Pixels>, cx: &mut Context<Self>) {
        let b = self.timeline.at.get();
        let t = fraction(b, at) * whole;
        let held = self.timeline.holding.unwrap_or(0);
        let last = self.open_song(i, cx).is_some_and(|(_, set, _)| i + 1 == set.songs.len());
        let tool = self.timeline.tool;
        self.change_song(i, cx, |s| match tool {
            Tool::Start => {
                let most = if last { whole } else { s.recorded().or(s.leave).unwrap_or(whole) };
                s.from = t.min(most - LEAST_LEFT).max(0.);
            }
            Tool::Leave if !last => {
                s.forget_recorded_mix();
                s.leave = Some(t.max(s.from + LEAST_LEFT).min(whole - 2.));
            }
            Tool::Line(knob) => {
                let y = unpx(at.y - b.origin.y) - MARK_H / 2.;
                let (low, high) = knob.range();
                let v = high - (y / (unpx(b.size.height) - MARK_H).max(1.)).clamp(0., 1.) * (high - low);
                let v = if (v - knob.rest()).abs() < 0.05 * (high - low) { knob.rest() } else { v };
                let line = s.script.line(knob);
                if held < line.len() {
                    let before = held.checked_sub(1).map_or(0., |k| line[k].0);
                    let after = line.get(held + 1).map_or(whole, |p| p.0);
                    line[held] = (t.clamp(before, after), v.clamp(low, high));
                }
            }
            _ => {}
        });
    }
}

fn stroke(points: &[Point<Pixels>], wide: f32, color: gpui::Rgba, window: &mut Window) {
    let mut path = PathBuilder::stroke(px(wide));
    for (i, p) in points.iter().enumerate() {
        if i == 0 { path.move_to(*p) } else { path.line_to(*p) }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn shape_graph(shape: Shape) -> AnyElement {
    let key = |name: &'static str, color| div().flex().items_center().gap(px(6.)).child(div().w(px(14.)).h(px(3.)).rounded_full().bg(color)).child(label(name, 12., FontWeight::SEMIBOLD, theme::text_2()));
    let extra = Knob::ALL.into_iter().filter(|k| *k != Knob::Volume).filter(|k| [What::Out(*k), What::In(*k)].iter().any(|w| shape.lines.iter().any(|(x, _)| x == w)));
    let echo = Pad::ALL.into_iter().filter(|p| shape.lines.iter().any(|(w, _)| *w == What::All(*p)));
    let names: Vec<&str> = extra.map(Knob::name).chain(echo.map(Pad::name)).collect();
    let graph = canvas(|_, _, _| (), move |b, _, window, _| {
        window.paint_quad(fill(b, theme::panel()).corner_radii(px(12.)));
        let inner = Bounds::new(b.origin + point(px(14.), px(14.)), size(b.size.width - px(28.), b.size.height - px(28.)));
        let line = |what: What| -> Vec<Point<Pixels>> {
            let Some((_, points)) = shape.lines.iter().find(|(w, _)| *w == what) else { return Vec::new() };
            let mut at: Vec<(f32, f32)> = points.clone();
            at.insert(0, (0., value_at(points, 0.).unwrap_or(0.)));
            at.push((shape.beats, value_at(points, shape.beats).unwrap_or(0.)));
            let (low, high) = match what {
                What::Out(k) | What::In(k) => k.range(),
                What::All(_) => (0., 1.),
            };
            at.iter().map(|(beat, v)| inner.origin + point(inner.size.width * (beat / shape.beats).min(1.), inner.size.height * (1. - (v - low) / (high - low)))).collect()
        };
        for (what, wide, color) in shape.lines.iter().map(|(w, _)| match w {
            What::Out(Knob::Volume) => (*w, 3., theme::text_2()),
            What::In(Knob::Volume) => (*w, 3., theme::accent()),
            What::Out(_) => (*w, 1.5, super::equalizer::faded(theme::text_2(), 0.5)),
            _ => (*w, 1.5, super::equalizer::faded(theme::accent(), 0.5)),
        }) {
            stroke(&line(what), wide, color, window);
        }
    })
    .size_full();
    div()
        .flex_1()
        .min_h(px(60.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(div().flex_1().min_h_0().child(graph))
        .child(
            div()
                .flex_none()
                .flex()
                .gap(px(16.))
                .child(key("This song", theme::text_2()))
                .child(key("Next song", theme::accent()))
                .when(!names.is_empty(), |d| d.child(label(format!("Thin lines: {}", names.join(", ").to_lowercase()), 12., FontWeight::SEMIBOLD, theme::text_3()))),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn paint_song(b: Bounds<Pixels>, song: &Song, wave: Option<&Wave>, beat: f32, whole: f32, leave: Option<f32>, tool: Tool, window: &mut Window) {
    window.paint_quad(fill(b, theme::panel()).corner_radii(px(12.)));
    let x = |t: f32| b.origin.x + b.size.width * (t / whole).clamp(0., 1.);
    let step = b.size.width / COLUMNS as f32;
    let places: Vec<f32> = (0..COLUMNS).map(|c| song.script.place_at((c as f32 + 0.5) / COLUMNS as f32 * whole, beat)).collect();
    let middle = b.origin.y + b.size.height / 2.;
    for (c, place) in places.iter().enumerate() {
        let t = (c as f32 + 0.5) / COLUMNS as f32 * whole;
        let loud = wave.and_then(|w| w.loud.get((place * 2.) as usize)).map_or(0., |v| f32::from(*v) / 255.);
        let h = (b.size.height - px(MARK_H)) * (loud * loud).max(0.02);
        let used = t >= song.from && leave.is_none_or(|l| t <= l);
        let color = super::equalizer::faded(theme::accent(), if used { 0.55 } else { 0.16 });
        window.paint_quad(fill(Bounds::new(point(b.origin.x + step * c as f32, middle - h / 2.), size((step - px(1.)).max(px(1.)), h)), color));
    }
    for (from, to) in song.loops() {
        let area = Bounds::new(point(x(from), b.origin.y), size(x(to) - x(from), b.size.height));
        window.paint_quad(fill(area, gpui::rgba(if tool == Tool::Loop { 0xffffff33 } else { 0xffffff1a })).corner_radii(px(6.)));
    }
    let line = |t: f32, wide: f32, color: gpui::Rgba, window: &mut Window| {
        window.paint_quad(fill(Bounds::new(point(x(t) - px(wide / 2.), b.origin.y), size(px(wide), b.size.height)), color));
    };
    for cue in &song.cues {
        if let Some(c) = places.windows(2).position(|p| p[0] <= *cue && p[1] >= *cue) {
            let t = (c as f32 + 1.) / COLUMNS as f32 * whole;
            line(t, 2., theme::text(), window);
            window.paint_quad(fill(Bounds::new(point(x(t) - px(1.), b.origin.y), size(px(10.), px(8.))), theme::text()).corner_radii(px(2.)));
        }
    }
    line(song.from, if tool == Tool::Start { 4. } else { 2. }, theme::text(), window);
    if let Some(l) = leave {
        line(l, if tool == Tool::Leave { 4. } else { 2. }, theme::text(), window);
    }
    let (top, tall) = (b.origin.y + px(MARK_H / 2.), b.size.height - px(MARK_H));
    let on = if let Tool::Line(knob) = tool { Some(knob) } else { None };
    let lines = song.script.lines.iter().filter(|(k, _)| *k != Knob::Speed);
    let empty = on.filter(|k| !song.script.lines.iter().any(|(x, _)| x == k)).map(|k| (k, Vec::new()));
    for (knob, points) in lines.chain(&empty) {
        let spot = |(t, v): (f32, f32)| point(x(t), top + tall * level_y(*knob, v));
        let ends = |t: f32| (t, value_at(points, t).unwrap_or(knob.rest()));
        let all: Vec<_> = [ends(0.)].into_iter().chain(points.iter().copied()).chain([ends(whole)]).map(spot).collect();
        let mine = on == Some(*knob);
        stroke(&all, if mine { 3. } else { 1.5 }, super::equalizer::faded(theme::text(), if mine { 1. } else { 0.35 }), window);
        for at in points.iter().filter(|_| mine).map(|p| spot(*p)) {
            window.paint_quad(fill(Bounds::new(at - point(px(5.), px(5.)), size(px(10.), px(10.))), theme::text()).corner_radii(px(5.)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_go_in_order_and_the_nearest_one_is_picked() {
        let mut line = Vec::new();
        for (t, v) in [(5., 1.), (1., 0.), (3., 0.5)] {
            put_point(&mut line, t, v);
        }
        assert_eq!(line, [(1., 0.), (3., 0.5), (5., 1.)]);
        assert_eq!(nearest(&line, |(t, _)| (t - 3.2).abs() * 10.), Some(1));
        assert_eq!(nearest(&line, |_| 40.), None);
        assert_eq!([level_y(Knob::Volume, 1.), level_y(Knob::Bass, 0.), level_y(Knob::Filter, -1.)], [0., 0.5, 1.]);
    }
}
