use gpui::{AnimationExt, AnyElement, Context, FontWeight, IntoElement, MouseButton, ParentElement, SharedString, SpringAnimation, Styled, Window, div, prelude::*, relative};

use super::library::{CARD_R, PANEL_SPRING};
use super::setup::button;
use super::shell::Shell;
use super::side::rail_button;
use super::zoom::{px, unpx};
use super::{Model, label, theme};
use crate::effects;
use crate::made::{self, Made};

const PART: f32 = 0.66;
const HEIGHTS: (f32, f32) = (370., 460.);
const ABOVE: f32 = 40.;
const AROUND: f32 = 172.;
const NEW: &str = "eq 125 -6  250 -3  2k +4  8k -8\ncrush 0.2\n";
const WORDS: [(&str, &str); 6] = [
    ("name", "what the button says"),
    ("eq", "a band and how much louder or quieter: 125 -9  2k +5"),
    ("filter", "-1 keeps the low end, 1 keeps the high end"),
    ("underwater, echo, reverb", "0 to 1"),
    ("phone, crush", "0 to 1"),
    ("stutter", "beats, 0.125 to 1"),
];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Pull {
    #[default]
    Equalizer,
    Effect(u64),
    Mix(usize),
    Song(usize),
}

#[derive(Default)]
pub(super) struct Pulled {
    last: Pull,
    lines_of: Option<Pull>,
    sure: Option<u64>,
}

impl Model {
    pub fn toggle_pull(&mut self, pull: Pull) {
        self.pull = (self.pull != Some(pull)).then_some(pull).filter(|_| effects::available());
        self.fx_changed();
    }

    pub fn close_pull(&mut self) {
        self.pull = None;
        self.fx_changed();
    }

    pub fn look_at_effects(&mut self) -> bool {
        let Some(dir) = made::folder("effects") else { return false };
        let changed = made::look(&dir, &mut self.made);
        if changed {
            let ids: Vec<u64> = self.made.iter().map(|m| m.id).collect();
            if super::dj_keys::give_keys(&mut self.prefs, &ids) {
                self.prefs.save();
            }
            self.fx_changed();
        }
        changed
    }

    pub(super) fn add_effect(&mut self, name: &str, text: &str, on: bool) {
        let added = made::folder("effects").and_then(|dir| made::add(&dir, &mut self.made, name, text));
        self.look_at_effects();
        if let Some(id) = added {
            let ids = [id];
            if super::dj_keys::give_keys(&mut self.prefs, &ids) {
                self.prefs.save();
            }
            self.made.iter_mut().filter(|m| m.id == id).for_each(|m| m.on = on);
            self.pull = Some(Pull::Effect(id));
            self.fx_changed();
        }
    }

    pub(super) fn new_effect(&mut self) {
        let name = (1..).map(|n| format!("My effect {n}")).find(|n| !self.made.iter().any(|m| m.name() == n)).unwrap_or_default();
        self.add_effect(&name, &format!("name {name}\n{NEW}"), true);
    }

    pub(super) fn effect(&self, id: u64) -> Option<&Made> {
        self.made.iter().find(|m| m.id == id)
    }
}

pub(super) fn cheat_sheet(words: &[(&'static str, &'static str)]) -> gpui::Div {
    div().flex().flex_col().gap(px(10.)).children(words.iter().map(|(word, what)| {
        div().flex().flex_col().child(label(*word, 13., FontWeight::BOLD, theme::text())).child(label(*what, 12., FontWeight::NORMAL, theme::text_2()))
    }))
}

impl Shell {
    pub(super) fn pull_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let open = self.model.read(cx).pull;
        if let Some(pull) = open {
            self.pulled.last = pull;
        }
        let main = unpx(window.viewport_size().height) - AROUND;
        let full = (main * PART).clamp(HEIGHTS.0, HEIGHTS.1).min(main - ABOVE);
        let body = match self.pulled.last {
            Pull::Equalizer => self.equalizer_sheet(window, cx),
            Pull::Effect(id) => self.effect_editor(id, window, cx),
            Pull::Mix(i) => self.mix_sheet(i, window, cx),
            Pull::Song(i) => self.song_sheet(i, window, cx),
        };
        let sheet = div()
            .id("pull")
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .occlude()
            .overflow_hidden()
            .rounded(px(CARD_R))
            .bg(theme::raised())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().w_full().h(px(full)).p(px(20.)).flex().flex_col().gap(px(14.)).line_height(relative(1.25)).child(body));
        sheet
            .with_spring("pull-h", SpringAnimation::new(PANEL_SPRING).to(px(if open.is_some() { full } else { 0. })), move |el, h| {
                let h = unpx(h).max(0.);
                if h < 0.5 { el.invisible().h_0() } else { el.h(px(h)) }
            })
            .into_any_element()
    }

    pub(super) fn pull_head(&self, title: impl Into<SharedString>, controls: Vec<AnyElement>, cx: &mut Context<Self>) -> gpui::Div {
        div().flex_none().min_h(px(40.)).flex().items_center().gap(px(10.)).child(div().flex_1().min_w_0().child(label(title, 22., FontWeight::BOLD, theme::text()))).children(controls).child(
            rail_button("pull-close", "close", false).hover(|s| s.bg(theme::selected())).on_click(cx.listener(|this, _, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.close_pull();
                    cx.notify();
                })
            })),
        )
    }

    pub(super) fn sync_lines(&mut self, of: Pull, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.pulled.lines_of != Some(of) || self.lines.read(cx).text(cx).trim_end() != text.trim_end() {
            self.pulled.lines_of = Some(of);
            self.lines.update(cx, |l, cx| l.set(text, window, cx));
        }
    }

    pub(super) fn lines_typed(&mut self, cx: &mut Context<Self>) {
        let text = self.lines.read(cx).text(cx);
        let fault = match self.pulled.lines_of {
            Some(Pull::Effect(id)) => self.model.update(cx, |m, cx| {
                let made = m.made.iter_mut().find(|m| m.id == id)?;
                made.write(text);
                let fault = made.effect.as_ref().err().cloned();
                m.fx_changed();
                cx.notify();
                fault
            }),
            Some(Pull::Mix(i)) => self.mix_typed(i, text, cx),
            _ => None,
        };
        self.lines.update(cx, |l, _| l.fault = fault);
        cx.notify();
    }

    fn effect_editor(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((name, text, fault, code, on)) = self.model.read(cx).effect(id).map(|m| (m.name().to_owned(), m.text.clone(), m.effect.as_ref().err().cloned(), m.code(), m.on)) else {
            return self.pull_head("", Vec::new(), cx).into_any_element();
        };
        self.sync_lines(Pull::Effect(id), &text, window, cx);
        self.lines.update(cx, |l, _| l.fault = fault);
        let sure = self.pulled.sure == Some(id);
        let small = |id: &'static str, text: &'static str| button(id, text, false).bg(theme::selected()).hover(|s| s.bg(theme::track())).self_center();
        let controls = vec![
            super::switch("fx-on", on).on_click(cx.listener(move |this, _, _, cx| this.press_effect(super::dj_keys::Act::Made(id), !on, cx))).into_any_element(),
            small("fx-copy", "Copy code")
                .when(code.is_none(), |d| d.opacity(0.4))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(code) = code.clone() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(code));
                        this.model.update(cx, |m, cx| m.show_notice("Effect code copied".into(), cx));
                    }
                }))
                .into_any_element(),
            small("fx-delete", if sure { "Delete for good" } else { "Delete" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.pulled.sure.replace(id) != Some(id) {
                        cx.notify();
                        return;
                    }
                    this.pulled.sure = None;
                    this.model.update(cx, |m, cx| {
                        if let Some(at) = m.made.iter().position(|m| m.id == id) {
                            m.made.remove(at).delete();
                        }
                        m.close_pull();
                        cx.notify();
                    });
                }))
                .into_any_element(),
        ];
        self.editor(name, controls, None, cheat_sheet(&WORDS), cx)
    }

    pub(super) fn editor(&self, name: String, controls: Vec<AnyElement>, above: Option<gpui::Div>, words: gpui::Div, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.pull_head(name, controls, cx))
            .children(above)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(20.))
                    .child(div().id("lines").flex_1().min_w_0().h_full().overflow_y_scroll().p(px(8.)).rounded(px(14.)).bg(theme::panel()).child(self.lines.clone()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.lines.update(cx, |l, cx| l.wake(window, cx)))))
                    .child(div().id("words").w(px(230.)).flex_none().h_full().overflow_y_scroll().child(words)),
            )
            .into_any_element()
    }
}
