use gpui::{Context, Entity, EventEmitter, Focusable, FontWeight, IntoElement, ParentElement, Render, Styled, Subscription, Window, div, prelude::*};

use super::text_input::{InputEvent, TextInput};
use super::zoom::px;
use super::{label, theme};
use crate::effects::script::Fault;

const ROWS_MOST: usize = 60;

pub(super) struct Typed;

pub(super) struct TextLines {
    rows: Vec<(Entity<TextInput>, Subscription)>,
    pub(super) fault: Option<Fault>,
}

impl EventEmitter<Typed> for TextLines {}

impl TextLines {
    pub(super) fn new() -> Self {
        Self { rows: Vec::new(), fault: None }
    }

    pub(super) fn text(&self, cx: &gpui::App) -> String {
        self.rows.iter().map(|(r, _)| format!("{}\n", r.read(cx).text())).collect()
    }

    pub(super) fn set(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.rows.clear();
        for line in text.lines().chain(text.is_empty().then_some("")) {
            self.insert(self.rows.len(), line, window, cx);
        }
        self.fault = None;
        cx.notify();
    }

    fn insert(&mut self, at: usize, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.len() >= ROWS_MOST {
            return;
        }
        let row = cx.new(|cx| {
            let mut row = TextInput::new("", cx).in_lines();
            row.set_text(text, cx);
            row
        });
        let heard = cx.subscribe_in(&row, window, |this, row, e: &InputEvent, window, cx| {
            if let Some(at) = this.rows.iter().position(|(r, _)| r == row) {
                this.hear(at, e, window, cx);
            }
        });
        self.rows.insert(at, (row, heard));
    }

    fn focus(&self, at: usize, cursor: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((row, _)) = self.rows.get(at) {
            window.focus(&row.read(cx).focus_handle(cx), cx);
            row.update(cx, |r, cx| r.put_cursor(cursor, cx));
        }
    }

    pub(super) fn wake(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.iter().any(|(row, _)| row.read(cx).focus_handle(cx).is_focused(window)) {
            let last = self.rows.len() - 1;
            self.focus(last, usize::MAX, window, cx);
        }
    }

    fn hear(&mut self, at: usize, e: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            InputEvent::Step(by) => {
                let column = self.rows[at].0.read(cx).cursor();
                if let Some(to) = at.checked_add_signed(*by).filter(|to| *to < self.rows.len()) {
                    self.focus(to, column, window, cx);
                }
                return;
            }
            InputEvent::Lines(text) => {
                let mut parts = text.split('\n').map(|l| l.trim_end_matches('\r').to_owned());
                let first = parts.next().unwrap_or_default();
                self.rows[at].0.update(cx, |r, cx| r.set_text(&first, cx));
                let rest: Vec<String> = parts.collect();
                for (i, line) in rest.iter().enumerate() {
                    self.insert(at + 1 + i, line, window, cx);
                }
                self.focus((at + rest.len()).min(self.rows.len() - 1), 0, window, cx);
            }
            InputEvent::Join if at > 0 => {
                let (gone, _) = self.rows.remove(at);
                let before = self.rows[at - 1].0.clone();
                let start = before.read(cx).text().to_owned();
                let whole = format!("{start}{}", gone.read(cx).text());
                before.update(cx, |r, cx| r.set_text(&whole, cx));
                self.focus(at - 1, start.len(), window, cx);
            }
            InputEvent::Changed(_) => {}
            InputEvent::Join | InputEvent::Submit(_) => return,
        }
        cx.emit(Typed);
        cx.notify();
    }
}

impl Render for TextLines {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w_full().flex().flex_col().children(self.rows.iter().enumerate().map(|(i, (row, _))| {
            let wrong = self.fault.as_ref().filter(|f| f.line == i);
            div()
                .w_full()
                .min_h(px(28.))
                .px(px(10.))
                .py(px(3.))
                .rounded(px(8.))
                .flex()
                .flex_col()
                .when(wrong.is_some(), |d| d.bg(theme::raised()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(div().w(px(18.)).flex_none().flex().justify_end().child(label((i + 1).to_string(), 12., FontWeight::NORMAL, theme::text_3())))
                        .child(div().flex_1().min_w_0().child(row.clone())),
                )
                .children(wrong.map(|f| div().pl(px(30.)).child(label(f.what.clone(), 12., FontWeight::SEMIBOLD, theme::danger_text()))))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn lines_split_join_and_take_pasted_text(cx: &mut gpui::TestAppContext) {
        let (lines, cx) = cx.add_window_view(|_, _| TextLines::new());
        cx.update(|window, cx| {
            lines.update(cx, |l, cx| {
                l.set("name a\neq 125 -9", window, cx);
                assert_eq!(l.text(cx), "name a\neq 125 -9\n");
                l.hear(0, &InputEvent::Lines("na\nme a".into()), window, cx);
                assert_eq!(l.text(cx), "na\nme a\neq 125 -9\n");
                l.hear(1, &InputEvent::Join, window, cx);
                assert_eq!(l.text(cx), "name a\neq 125 -9\n");
                assert_eq!(l.rows[0].0.read(cx).cursor(), 2, "the cursor stays where the lines met");
                l.hear(0, &InputEvent::Join, window, cx);
                l.set("", window, cx);
                assert_eq!(l.text(cx), "\n");
                window.blur(cx);
                l.set("name a\nphone 1", window, cx);
                l.wake(window, cx);
                assert!(l.rows[1].0.read(cx).focus_handle(cx).is_focused(window), "a click under the text goes to its last line");
                assert_eq!(l.rows[1].0.read(cx).cursor(), 7);
            });
        });
    }
}
