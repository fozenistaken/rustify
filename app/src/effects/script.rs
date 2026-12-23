use super::dsp::{BANDS, EQ_MAX, Pad, Params};

pub const NAME_LONGEST: usize = 40;
pub const TEXT_LONGEST: usize = 2000;
pub const SHAPE_BEATS: (f32, f32) = (1., 64.);
const LINES_MOST: usize = 24;
const POINTS_MOST: usize = 64;

#[derive(Clone, PartialEq, Debug)]
pub struct Fault {
    pub line: usize,
    pub what: String,
}

type Told<T> = Result<T, String>;

pub type Points = Vec<(f32, f32)>;

pub fn value_at(points: &[(f32, f32)], x: f32) -> Option<f32> {
    let next = points.partition_point(|(at, _)| *at <= x);
    let before = next.checked_sub(1).map(|i| points[i]);
    match (before, points.get(next)) {
        (Some((x0, y0)), Some((x1, y1))) => Some(y0 + (y1 - y0) * (x - x0) / (x1 - x0)),
        (Some((_, y)), None) | (None, Some(&(_, y))) => Some(y),
        (None, None) => None,
    }
}

fn number(word: &str) -> Told<f32> {
    let (digits, times) = word.strip_suffix(['k', 'K']).map_or((word, 1.), |w| (w, 1000.));
    digits.parse::<f32>().ok().map(|v| v * times).filter(|v| v.is_finite()).ok_or_else(|| format!("\"{word}\" is not a number"))
}

fn within(v: f32, low: f32, high: f32) -> Told<f32> {
    if (low..=high).contains(&v) { Ok(v) } else { Err(format!("{v} is outside {low} to {high}")) }
}

fn pairs(words: &[&str]) -> Told<Points> {
    if words.is_empty() || !words.len().is_multiple_of(2) {
        return Err("Write the numbers in pairs".into());
    }
    words.chunks(2).map(|p| Ok((number(p[0])?, number(p[1])?))).collect()
}

fn read_lines(text: &str, mut take: impl FnMut(&str, &[&str], &str) -> Told<()>) -> Result<(), Fault> {
    if text.len() > TEXT_LONGEST {
        return Err(Fault { line: 0, what: format!("The text is longer than {TEXT_LONGEST} letters") });
    }
    for (line, whole) in text.lines().enumerate() {
        let words: Vec<&str> = whole.split_whitespace().collect();
        let Some((first, rest)) = words.split_first().filter(|(w, _)| !w.starts_with('#')) else { continue };
        let after = whole.trim_start()[first.len()..].trim();
        take(&first.to_lowercase(), rest, after).map_err(|what| Fault { line, what })?;
    }
    Ok(())
}

pub fn clean_name(name: &str) -> String {
    let plain: String = name.chars().filter(|c| !c.is_control()).collect();
    plain.trim().chars().take(NAME_LONGEST).collect()
}

fn pad_named(word: &str) -> Option<Pad> {
    Pad::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(word))
}

fn pad_range(pad: Pad) -> (f32, f32) {
    if pad == Pad::Loop { (0.125, 1.) } else { (0., 1.) }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Effect {
    pub name: String,
    pub eq: [f32; BANDS.len()],
    pub filter: f32,
    pub levels: [f32; Pad::ALL.len()],
}

impl Effect {
    pub fn read(text: &str) -> Result<Self, Fault> {
        let mut e = Self::default();
        read_lines(text, |first, words, rest| {
            match first {
                "name" => {
                    e.name = clean_name(rest);
                }
                "eq" => {
                    for (hz, db) in pairs(words)? {
                        let band = BANDS.iter().position(|b| *b == hz);
                        let band = band.ok_or_else(|| format!("There is no {hz} band. Use 31, 62, 125, 250, 500, 1k, 2k, 4k, 8k or 16k"))?;
                        e.eq[band] = within(db, -EQ_MAX, EQ_MAX)?;
                    }
                }
                "filter" => e.filter = within(number(rest)?, -1., 1.)?,
                word => {
                    let pad = pad_named(word).ok_or_else(|| format!("\"{word}\" is not one of name, eq, filter, underwater, echo, reverb, stutter, phone or crush"))?;
                    let (low, high) = pad_range(pad);
                    e.levels[pad as usize] = within(number(rest)?, low, high)?;
                }
            }
            Ok(())
        })?;
        if e.name.is_empty() {
            return Err(Fault { line: 0, what: "It needs a name line".into() });
        }
        Ok(e)
    }

    pub fn write(&self) -> String {
        let mut text = format!("name {}\n", self.name);
        let bands: Vec<String> = BANDS.iter().zip(self.eq).filter(|(_, db)| *db != 0.).map(|(hz, db)| format!("{} {db:+}", hz_word(*hz))).collect();
        if !bands.is_empty() {
            text += &format!("eq {}\n", bands.join("  "));
        }
        if self.filter != 0. {
            text += &format!("filter {}\n", self.filter);
        }
        for pad in Pad::ALL {
            let level = self.levels[pad as usize];
            if level != 0. {
                text += &format!("{} {level}\n", pad.name().to_lowercase());
            }
        }
        text
    }
}

pub fn hz_word(hz: f32) -> String {
    if hz >= 1000. { format!("{}k", hz / 1000.) } else { hz.to_string() }
}

impl Params {
    pub fn with(mut self, effects: impl Iterator<Item = Effect>) -> Self {
        for e in effects {
            self.filter = (self.filter + e.filter).clamp(-1., 1.);
            self.eq.iter_mut().zip(e.eq).for_each(|(a, b)| *a = (*a + b).clamp(-2. * EQ_MAX, 2. * EQ_MAX));
            self.levels.iter_mut().zip(e.levels).for_each(|(a, b)| *a = a.max(b));
        }
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Knob {
    Volume,
    High,
    Mid,
    Bass,
    Filter,
    Speed,
}

impl Knob {
    pub const ALL: [Knob; 6] = [Knob::Volume, Knob::High, Knob::Mid, Knob::Bass, Knob::Filter, Knob::Speed];

    pub const fn name(self) -> &'static str {
        match self {
            Knob::Volume => "Volume",
            Knob::High => "High",
            Knob::Mid => "Mid",
            Knob::Bass => "Bass",
            Knob::Filter => "Filter",
            Knob::Speed => "Speed",
        }
    }

    pub const fn rest(self) -> f32 {
        if matches!(self, Knob::Volume | Knob::Speed) { 1. } else { 0. }
    }

    pub const fn range(self) -> (f32, f32) {
        match self {
            Knob::Volume => (0., 1.),
            Knob::Speed => (0.5, 1.5),
            _ => (-1., 1.),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    Out(Knob),
    In(Knob),
    All(Pad),
}

impl What {
    fn read(who: &str, what: &str) -> Told<Self> {
        let knob = || Knob::ALL.into_iter().find(|k| *k != Knob::Speed && k.name().eq_ignore_ascii_case(what)).ok_or_else(|| format!("\"{what}\" is not one of volume, high, mid, bass or filter"));
        match who {
            "out" => knob().map(What::Out),
            "in" => knob().map(What::In),
            "all" => pad_named(what).map(What::All).ok_or_else(|| format!("\"{what}\" is not one of underwater, echo, reverb, stutter, phone or crush")),
            _ => Err(format!("\"{who}\" is not one of length, out, in or all")),
        }
    }

    fn write(self) -> String {
        let (who, what) = match self {
            What::Out(k) => ("out", k.name()),
            What::In(k) => ("in", k.name()),
            What::All(p) => ("all", p.name()),
        };
        format!("{who} {}", what.to_lowercase())
    }

    fn range(self) -> (f32, f32) {
        match self {
            What::Out(k) | What::In(k) => k.range(),
            What::All(_) => (0., 1.),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    pub beats: f32,
    pub lines: Vec<(What, Points)>,
}

impl Shape {
    pub fn read(text: &str) -> Result<Self, Fault> {
        let mut shape = Self { beats: 0., lines: Vec::new() };
        read_lines(text, |first, words, rest| {
            if first == "length" {
                shape.beats = within(number(rest)?, SHAPE_BEATS.0, SHAPE_BEATS.1)?;
                return Ok(());
            }
            let (what, numbers) = words.split_first().ok_or("Say what it changes, such as volume")?;
            let what = What::read(first, &what.to_lowercase())?;
            let points = pairs(numbers)?;
            let (low, high) = what.range();
            for (beat, v) in &points {
                within(*beat, 0., SHAPE_BEATS.1)?;
                within(*v, low, high)?;
            }
            if points.windows(2).any(|p| p[1].0 < p[0].0) {
                return Err("The beats have to go up".into());
            }
            if shape.lines.len() == LINES_MOST || points.len() > POINTS_MOST {
                return Err("That is too much for one transition".into());
            }
            shape.lines.retain(|(w, _)| *w != what);
            shape.lines.push((what, points));
            Ok(())
        })?;
        if shape.beats == 0. {
            return Err(Fault { line: 0, what: "It needs a length line".into() });
        }
        Ok(shape)
    }

    pub fn write(&self) -> String {
        let mut text = format!("length {}\n", self.beats);
        for (what, points) in &self.lines {
            let points: Vec<String> = points.iter().map(|(beat, v)| format!("{} {}", tidy(*beat), tidy(*v))).collect();
            text += &format!("{} {}\n", what.write(), points.join("  "));
        }
        text
    }

    pub fn at(&self, what: What, beat: f32) -> Option<f32> {
        self.lines.iter().find(|(w, _)| *w == what).and_then(|(_, points)| value_at(points, beat))
    }
}

fn tidy(v: f32) -> f32 {
    (v * 1000.).round() / 1000.
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Style {
    #[default]
    Blend,
    BassSwap,
    EchoOut,
    Filter,
    Cut,
}

impl Style {
    pub const ALL: [Style; 5] = [Style::Blend, Style::BassSwap, Style::EchoOut, Style::Filter, Style::Cut];

    pub const fn name(self) -> &'static str {
        match self {
            Style::Blend => "Blend",
            Style::BassSwap => "Bass swap",
            Style::EchoOut => "Echo out",
            Style::Filter => "Filter",
            Style::Cut => "Cut",
        }
    }

    pub fn shape(self, beats: u8) -> Shape {
        let b = f32::from(beats.max(1));
        let half = b / 2.;
        let (out, new, all) = (What::Out, What::In, What::All);
        let fade = |k: Knob, who: fn(Knob) -> What, a: f32, z: f32| (who(k), vec![(0., a), (b, z)]);
        let lines = match self {
            Style::Blend => vec![fade(Knob::Volume, out, 1., 0.), fade(Knob::Volume, new, 0., 1.)],
            Style::BassSwap => vec![
                (out(Knob::Volume), vec![(0., 1.), (half, 1.), (b, 0.)]),
                (new(Knob::Volume), vec![(0., 0.), (half, 1.)]),
                (out(Knob::Bass), vec![(half, 0.), (half, -1.)]),
                (new(Knob::Bass), vec![(0., -1.), (half, -1.), (half, 0.)]),
            ],
            Style::EchoOut => vec![
                (out(Knob::Volume), vec![(half, 1.), (half, 0.)]),
                (new(Knob::Volume), vec![(0., 0.), (half, 0.), (half, 1.)]),
                (all(Pad::Echo), vec![(0., 1.), (half, 1.), (half, 0.)]),
            ],
            Style::Filter => vec![
                (out(Knob::Volume), vec![(0., 1.), (half, 1.), (b, 0.)]),
                (new(Knob::Volume), vec![(0., 0.), (half, 1.)]),
                fade(Knob::Filter, out, 0., 0.9),
                (new(Knob::Filter), vec![(0., -0.8), (b, 0.)]),
            ],
            Style::Cut => vec![(out(Knob::Volume), vec![(0., 0.)]), (new(Knob::Volume), vec![(0., 1.)])],
        };
        Shape { beats: if self == Style::Cut { 1. } else { b }, lines }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    Loop(u8),
    Jump(f32),
    Match(bool),
    Lock(bool),
    Pad(u8, bool),
    Rest(f32),
    Brake(f32),
    Scratch(Points),
    Load,
    Next,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Script {
    pub lines: Vec<(Knob, Points)>,
    pub fade: Points,
    pub steps: Vec<(f32, Step)>,
}

impl Script {
    pub fn line(&mut self, knob: Knob) -> &mut Points {
        let at = self.lines.iter().position(|(k, _)| *k == knob).unwrap_or_else(|| {
            self.lines.push((knob, Vec::new()));
            self.lines.len() - 1
        });
        &mut self.lines[at].1
    }

    pub fn first(&self, step: &Step) -> Option<f32> {
        self.steps.iter().find(|(_, s)| s == step).map(|(at, _)| *at)
    }

    fn walk(&self, beat: f32, mut each: impl FnMut(f32, f32, Option<f32>)) {
        let (mut since, mut place, mut ring) = (0., 0., None::<f32>);
        let now = |t: f32, since: f32, place: f32, ring: Option<f32>| match ring {
            Some(long) => place - long + (t - since) % long,
            None => place + t - since,
        };
        each(since, place, ring);
        for (at, step) in &self.steps {
            let here = now(*at, since, place, ring);
            (since, place, ring) = match step {
                Step::Loop(0) => (*at, here, None),
                Step::Loop(beats) => (*at, here, Some(f32::from(*beats) * beat)),
                Step::Jump(to) => (*at, *to, None),
                _ => continue,
            };
            each(since, place, ring);
        }
    }

    pub fn place_at(&self, t: f32, beat: f32) -> f32 {
        let mut found = t;
        self.walk(beat, |since, place, ring| {
            if since <= t {
                found = ring.map_or(place + t - since, |long| place - long + (t - since) % long);
            }
        });
        found
    }

    pub fn lasts(&self, seconds: f32, beat: f32) -> f32 {
        let mut end = seconds;
        self.walk(beat, |since, place, _| end = since + (seconds - place).max(0.));
        end
    }

    pub fn thin_out(&mut self) {
        for points in self.lines.iter_mut().map(|(_, p)| p).chain([&mut self.fade]) {
            *points = thinned(points, 0.012);
        }
        self.lines.retain(|(knob, points)| points.iter().any(|(_, v)| *v != knob.rest()));
    }
}

pub fn thinned(points: &[(f32, f32)], off: f32) -> Points {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return Vec::new() };
    let far = points.iter().enumerate().map(|(i, (x, y))| (i, (y - value_at(&[*first, *last], *x).unwrap_or(*y)).abs())).max_by(|a, b| a.1.total_cmp(&b.1));
    match far {
        Some((i, d)) if d > off && i > 0 && i < points.len() - 1 => {
            let mut left = thinned(&points[..=i], off);
            left.pop();
            left.extend(thinned(&points[i..], off));
            left
        }
        _ if points.len() == 1 => vec![*first],
        _ => vec![*first, *last],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_effect_reads_from_text_and_writes_the_same_back() {
        let e = Effect::read("# mine\nname  Old radio\neq    125 -9   250 -4   2k +5   8k -8\n\nfilter 0.2\ncrush 0.3\nStutter 0.5").unwrap();
        assert_eq!((e.name.as_str(), e.eq, e.filter), ("Old radio", [0., 0., -9., -4., 0., 0., 5., 0., -8., 0.], 0.2));
        assert_eq!((e.levels[Pad::Crush as usize], e.levels[Pad::Loop as usize]), (0.3, 0.5));
        assert_eq!(Effect::read(&e.write()).unwrap(), e);
    }

    #[test]
    fn mistakes_name_their_line() {
        for (text, line, part) in [
            ("name a\neq 300 2", 1, "no 300 band"),
            ("name a\n\nfilter loud", 2, "not a number"),
            ("name a\ncrush 3", 1, "outside 0 to 1"),
            ("name a\neq 125", 1, "pairs"),
            ("run a.exe\nname a", 0, "\"run\" is not one of"),
            ("name a\nfilter NaN", 1, "not a number"),
            ("crush 1", 0, "name line"),
        ] {
            let fault = Effect::read(text).unwrap_err();
            assert!(fault.line == line && fault.what.contains(part), "{text}: {fault:?}");
        }
        assert!(Effect::read(&"#".repeat(TEXT_LONGEST + 1)).is_err());
        assert_eq!(Effect::read(&format!("name {}", "é".repeat(90))).unwrap().name.chars().count(), NAME_LONGEST);
    }

    #[test]
    fn effects_add_up_and_stay_in_range() {
        let e = Effect { filter: 0.7, eq: [EQ_MAX; 10], levels: [0.4; 6], ..Default::default() };
        let p = Params { filter: 0.6, ..Default::default() }.with([e.clone(), e.clone(), e].into_iter());
        assert_eq!((p.filter, p.eq, p.levels), (1., [2. * EQ_MAX; 10], [0.4; 6]));
    }

    #[test]
    fn a_song_with_loops_and_jumps_is_drawn_as_it_is_heard() {
        let s = Script { steps: vec![(10., Step::Loop(4)), (16., Step::Loop(0)), (20., Step::Jump(60.))], ..Default::default() };
        let places = [5., 10., 11., 12.5, 16., 18., 21.].map(|t| s.place_at(t, 0.5));
        assert_eq!(places, [5., 8., 9., 8.5, 8., 10., 61.]);
        assert_eq!((s.lasts(100., 0.5), Script::default().lasts(100., 0.5)), (60., 100.));
    }

    #[test]
    fn every_style_is_text_a_person_can_change() {
        for style in Style::ALL {
            for beats in [4, 16, 32] {
                let shape = style.shape(beats);
                assert_eq!(Shape::read(&shape.write()).unwrap(), shape, "{style:?}");
                let end = shape.beats;
                assert_eq!((shape.at(What::Out(Knob::Volume), end), shape.at(What::In(Knob::Volume), end)), (Some(0.), Some(1.)), "{style:?}");
            }
        }
        let cut = Style::BassSwap.shape(16);
        assert_eq!([7.9, 8., 12.].map(|b| cut.at(What::In(Knob::Bass), b)), [Some(-1.), Some(0.), Some(0.)]);
        assert_eq!(cut.at(What::In(Knob::High), 3.), None);
        for (text, part) in [("out volume 0 1", "length"), ("length 8\nout volume 4 1 2 0", "go up"), ("length 900", "outside"), ("length 8\nout speed 0 1", "not one of"), ("length 8\nin", "Say what")] {
            assert!(Shape::read(text).unwrap_err().what.contains(part), "{text}");
        }
    }
}
