use std::time::Duration;

use gpui::{AnyElement, ClipboardItem, Context, Entity, FontWeight, IntoElement, ParentElement, SharedString, Stateful, Styled, div, prelude::*};

use super::menu::slide;
use super::shell::Shell;
use super::text_input::{InputEvent, TextInput};
use super::zoom::px;
use super::{Model, icon, label, theme};
use crate::backend::{Msg, Request};
use crate::nav::Route;
use crate::player::Health;
use crate::player::soloist::DEVICE_NAME;
use crate::setup::{self, Status, Step};
use crate::store::Prefs;
use crate::web_api::auth::{self, REDIRECT_URI};

const COPIED_FOR: Duration = Duration::from_secs(2);
const FIELD_W: f32 = 220.;
const ID_FIELD_W: f32 = 290.;
const BAD_ID: &str = "A Client ID is 32 letters and digits (0–9, a–f).";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Copied {
    Redirect,
    Prompt,
}

#[derive(Default)]
pub struct State {
    status: Status,
    editing: Option<Step>,
    installing: Option<f32>,
    install_error: Option<String>,
    saving_key: bool,
    key_error: Option<String>,
    id_error: bool,
    pub signing_in: bool,
    copied: Option<Copied>,
}

impl State {
    fn install_label(&self, idle: &'static str) -> SharedString {
        match self.installing {
            Some(done) => format!("Downloading {}%", (done * 100.) as u32).into(),
            None => idle.into(),
        }
    }

    pub fn update_button(&self) -> SharedString {
        self.install_label("Update player")
    }

    pub fn install_error(&self) -> Option<&str> {
        self.install_error.as_deref()
    }
}

impl Model {
    pub fn open_step(&self) -> Option<Step> {
        let mut s = self.setup.status;
        s.signed_in = self.playback.signed_in != Some(false);
        match self.playback.health {
            Health::NotInstalled => s.player = false,
            Health::NoKey => s.key = false,
            Health::Running => (s.player, s.key) = (true, true),
            _ => {}
        }
        s.open_step()
    }

    pub fn refresh_setup(&mut self) {
        let saved = Prefs::load().client_id;
        if saved.is_some() && saved != self.prefs.client_id {
            self.prefs.client_id = saved;
            self.request(Request::ClientIdChanged);
        }
        let had_player = self.setup.status.player;
        self.setup.status = setup::status();
        if !self.setup.status.player && self.setup.install_error.is_none() && !crate::web_api::offline() {
            self.install_player();
        }
        if !had_player && self.setup.status.player && self.playback.health == Health::NotInstalled {
            self.request(Request::RestartPlayer);
        }
    }

    pub fn card_action(&mut self, request: Request) {
        match request {
            Request::InstallPlayer => self.install_player(),
            r => self.request(r),
        }
    }

    fn install_player(&mut self) {
        if self.setup.installing.is_none() {
            self.setup.installing = Some(0.);
            self.setup.install_error = None;
            self.request(Request::InstallPlayer);
        }
    }

    fn save_client_id(&mut self, text: &str) -> bool {
        let Some(id) = auth::parse_client_id(text) else {
            self.setup.id_error = true;
            return false;
        };
        self.setup.id_error = false;
        self.setup.editing = None;
        if setup::set_client_id(&mut self.prefs, id) {
            self.playback.signed_in = Some(false);
            self.playback.auth_error = None;
            self.request(Request::ClientIdChanged);
            self.go_to = Some(Route::Home);
        }
        self.setup.status = setup::status();
        true
    }

    fn save_key(&mut self, key: String) -> bool {
        if self.setup.saving_key || key.trim().is_empty() {
            return false;
        }
        self.setup.saving_key = true;
        self.setup.key_error = None;
        self.request(Request::SaveKey(key));
        true
    }

    fn sign_in(&mut self) {
        self.setup.signing_in = true;
        self.playback.pairing_ended = false;
        self.playback.auth_error = None;
        self.request(Request::SignIn);
    }

    pub fn setup_message(&mut self, msg: Msg) {
        match msg {
            Msg::InstallProgress(done) => self.setup.installing = self.setup.installing.map(|_| done),
            Msg::PlayerInstalled(res) => {
                self.setup.installing = None;
                match res {
                    Ok(()) => self.playback.health = Health::Starting,
                    Err(e) => self.setup.install_error = Some(e),
                }
                self.setup.status = setup::status();
            }
            Msg::KeySaved(res) => {
                self.setup.saving_key = false;
                match res {
                    Ok(()) => {
                        self.playback.health = Health::Starting;
                        self.setup.editing = None;
                    }
                    Err(e) => self.setup.key_error = Some(e),
                }
                self.setup.status = setup::status();
            }
            _ => {}
        }
    }
}

pub struct Inputs {
    client_id: Entity<TextInput>,
    key: Entity<TextInput>,
}

impl Inputs {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        let client_id = cx.new(|cx| TextInput::new("Paste your Client ID", cx));
        let key = cx.new(|cx| TextInput::new("Paste your player key", cx).masked());
        cx.subscribe(&client_id, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Submit(_) => this.submit_client_id(cx),
            InputEvent::Changed(_) => this.edit_setup(cx, |m| m.setup.id_error = false),
            InputEvent::Step(_) | InputEvent::Lines(_) | InputEvent::Join => {}
        })
        .detach();
        cx.subscribe(&key, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Submit(_) => this.submit_key(cx),
            InputEvent::Changed(_) => this.edit_setup(cx, |m| m.setup.key_error = None),
            InputEvent::Step(_) | InputEvent::Lines(_) | InputEvent::Join => {}
        })
        .detach();
        Self { client_id, key }
    }
}

pub(super) fn button(id: impl Into<gpui::ElementId>, text: impl Into<SharedString>, primary: bool) -> Stateful<gpui::Div> {
    let (bg, over, fg) = if primary {
        (theme::accent(), theme::accent(), theme::on_accent())
    } else {
        (theme::raised(), theme::selected(), theme::text())
    };
    div()
        .id(id)
        .min_h(px(40.))
        .px(px(18.))
        .py(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .self_start()
        .rounded(px(12.))
        .bg(bg)
        .hover(move |s| s.bg(over))
        .active(|s| s.opacity(0.85))
        .cursor_pointer()
        .child(label(text, 14., FontWeight::BOLD, fg))
}

fn boxed() -> gpui::Div {
    div().flex_1().min_w(px(FIELD_W)).min_h(px(40.)).px(px(12.)).py(px(8.)).flex().items_center().rounded(px(12.)).bg(theme::raised())
}

fn field(input: &Entity<TextInput>, min_w: f32, action: Stateful<gpui::Div>) -> gpui::Div {
    div().flex().flex_wrap().items_center().gap(px(8.)).child(boxed().min_w(px(min_w)).child(input.clone())).child(action)
}

fn hint(text: impl Into<SharedString>) -> gpui::Div {
    label(text, 14., FontWeight::NORMAL, theme::text_2())
}

fn error(text: impl Into<SharedString>) -> gpui::Div {
    label(text, 13., FontWeight::SEMIBOLD, theme::danger_text())
}

fn link(id: &'static str, text: &'static str, url: &'static str) -> Stateful<gpui::Div> {
    div().id(id).cursor_pointer().child(hint(text).underline()).on_click(move |_, _, cx| cx.open_url(url))
}

fn title(step: Step) -> &'static str {
    match step {
        Step::App => "Create your Spotify app",
        Step::Player => "Install the player",
        Step::Key => "Add your player key",
        Step::SignIn => "Sign in",
    }
}

impl Shell {
    fn edit_setup(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Model)) {
        self.model.update(cx, |m, cx| {
            f(m);
            cx.notify();
        });
    }

    fn submit_client_id(&mut self, cx: &mut Context<Self>) {
        let text = self.inputs.client_id.read(cx).text().to_owned();
        let saved = self.model.update(cx, |m, cx| {
            cx.notify();
            m.save_client_id(&text)
        });
        if saved {
            self.inputs.client_id.update(cx, |i, cx| i.set_text("", cx));
        }
    }

    fn submit_key(&mut self, cx: &mut Context<Self>) {
        let key = self.inputs.key.read(cx).text().to_owned();
        let sent = self.model.update(cx, |m, cx| {
            cx.notify();
            m.save_key(key)
        });
        if sent {
            self.inputs.key.update(cx, |i, cx| i.set_text("", cx));
        }
    }

    fn copy(&mut self, what: Copied, text: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.edit_setup(cx, |m| m.setup.copied = Some(what));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| this.edit_setup(cx, |m| m.setup.copied = None));
        })
        .detach();
    }

    fn toggle_step(&mut self, step: Step, cx: &mut Context<Self>) {
        let open = self.model.read(cx).setup.editing != Some(step);
        let id = self.model.read(cx).prefs.client_id.clone().unwrap_or_default();
        self.inputs.client_id.update(cx, |i, cx| i.set_text(if open && step == Step::App { &id } else { "" }, cx));
        self.inputs.key.update(cx, |i, cx| i.set_text("", cx));
        self.edit_setup(cx, |m| {
            m.setup.editing = open.then_some(step);
            (m.setup.id_error, m.setup.key_error) = (false, None);
        });
    }

    fn step_body(&mut self, step: Step, cx: &mut Context<Self>) -> gpui::Div {
        let state = &self.model.read(cx).setup;
        let body = div().flex().flex_col().gap(px(12.));
        match step {
            Step::App => {
                let copied = state.copied == Some(Copied::Redirect);
                let id_error = state.id_error;
                body.child(hint("Any app name works. Tick Web API. Spotify Premium is needed."))
                    .child(button("setup-dashboard", "Open Spotify dashboard", false).on_click(|_, _, cx| cx.open_url(setup::DASHBOARD_URL)))
                    .child(hint("Redirect URI"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(boxed().child(label(REDIRECT_URI, 14., FontWeight::NORMAL, theme::text())))
                            .child(
                                button("setup-copy-uri", if copied { "Copied" } else { "Copy" }, false)
                                    .on_click(cx.listener(|this, _, _, cx| this.copy(Copied::Redirect, REDIRECT_URI, cx))),
                            ),
                    )
                    .child(hint("Client ID"))
                    .child(field(
                        &self.inputs.client_id,
                        ID_FIELD_W,
                        button("setup-client-id", "Continue", true).on_click(cx.listener(|this, _, _, cx| this.submit_client_id(cx))),
                    ))
                    .when(id_error, |d| d.child(error(BAD_ID)))
            }
            Step::Player => {
                let installing = state.installing.map(|_| state.install_label("Downloading"));
                let failed = state.install_error.clone();
                let retry = if failed.is_some() { "Try again" } else { "Download from Spotify" };
                let body = match installing {
                    Some(progress) => body.child(label(progress, 14., FontWeight::BOLD, theme::text())),
                    None => body.child(
                        button("setup-install", retry, true)
                            .on_click(cx.listener(|this, _, _, cx| this.edit_setup(cx, Model::install_player))),
                    ),
                };
                body.children(failed.map(error))
                    .child(hint("The player comes from Spotify. Using it means you accept Spotify's terms."))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(16.))
                            .child(link("setup-terms", "Spotify's terms", setup::PLAYER_TERMS))
                            .child(link("setup-player-page", "About the player", setup::PLAYER_PAGE)),
                    )
            }
            Step::Key => {
                let saving = state.saving_key;
                let failed = state.key_error.clone();
                body.child(button("setup-key-page", "Open key page", false).on_click(|_, _, cx| cx.open_url(setup::KEY_URL)))
                    .child(field(
                        &self.inputs.key,
                        FIELD_W,
                        button("setup-key", if saving { "Saving…" } else { "Save" }, true)
                            .on_click(cx.listener(|this, _, _, cx| this.submit_key(cx))),
                    ))
                    .children(failed.map(error))
            }
            Step::SignIn => {
                let waiting = state.signing_in;
                let playback = &self.model.read(cx).playback;
                let failed = playback.auth_error.clone();
                body.child(hint("One sign-in covers your library, the player and Jam."))
                    .child(
                        button("setup-sign-in", if waiting { "Waiting for your browser" } else { "Sign in" }, true)
                            .on_click(cx.listener(|this, _, _, cx| this.edit_setup(cx, Model::sign_in))),
                    )
                    .children(failed.map(error))
            }
        }
    }

    pub(super) fn setup_page(&mut self, open: Step, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.model.read(cx).setup.editing;
        let prompt_copied = self.model.read(cx).setup.copied == Some(Copied::Prompt);
        let at = Step::ALL.iter().position(|&s| s == open).unwrap_or(0);
        let cards: Vec<AnyElement> = Step::ALL
            .into_iter()
            .enumerate()
            .map(|(i, step)| {
                let status = self.model.read(cx).setup.status;
                let current = step == open;
                let done = !current && (i < at || status.done(step));
                let changeable = done && matches!(step, Step::App | Step::Key);
                let shown = current || (changeable && editing == Some(step));
                let badge = div()
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(if current { theme::accent() } else { theme::raised() });
                let badge = if done {
                    badge.child(icon("check", 16., theme::text()))
                } else {
                    let color = if current { theme::on_accent() } else { theme::text_2() };
                    badge.child(label((i + 1).to_string(), 13., FontWeight::BOLD, color))
                };
                let head = div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(badge)
                    .child(label(title(step), 18., FontWeight::BOLD, if current || done { theme::text() } else { theme::text_2() }).flex_1())
                    .when(changeable, |d| {
                        d.child(
                            button(("setup-change", i), if editing == Some(step) { "Close" } else { "Change" }, false)
                                .self_center()
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_step(step, cx))),
                        )
                    });
                let progress = self.model.read(cx).setup.installing.filter(|_| step == Step::Player && !current);
                let head = head.children(progress.map(|_| hint(self.model.read(cx).setup.install_label("Downloading"))));
                let body = shown.then(|| slide(self.step_body(step, cx).pt(px(14.)).pl(px(40.)), ("setup-body", i), 0., -8.));
                div().flex().flex_col().p(px(16.)).rounded(px(16.)).bg(theme::card()).child(head).children(body).into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(24.))
            .max_w(px(720.))
            .child(label(format!("Set up {DEVICE_NAME}"), 32., FontWeight::BOLD, theme::text()).pb(px(8.)))
            .children(cards)
            .child(
                button("setup-ai", if prompt_copied { "Copied" } else { "Set up with AI" }, false)
                    .mt(px(8.))
                    .on_click(cx.listener(|this, _, _, cx| this.copy(Copied::Prompt, setup::AI_PROMPT, cx))),
            )
            .into_any_element()
    }

    pub(super) fn connection_row(&mut self, step: Step, name: &'static str, action: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.model.read(cx).setup.editing == Some(step);
        let body = editing.then(|| slide(self.step_body(step, cx).pt(px(8.)).pb(px(8.)), ("settings-body", step as usize), 0., -8.));
        div()
            .flex()
            .flex_col()
            .py(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .child(label(name, 14., FontWeight::NORMAL, theme::text()))
                    .child(
                        button(("connection", step as usize), if editing { "Close" } else { action }, false)
                            .self_center()
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_step(step, cx))),
                    ),
            )
            .children(body)
            .into_any_element()
    }
}
