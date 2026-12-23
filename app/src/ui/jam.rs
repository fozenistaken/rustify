use gpui::{AnyElement, App, Entity, FontWeight, IntoElement, ParentElement, Styled, div, prelude::*};

use super::zoom::px;
use super::{Model, art, icon, label, theme};
use crate::backend::Request;
use crate::jam::api::{self, Jam, JamLink, Member, Mode};
use crate::jam::worker::Action;

pub fn title(jam: &Jam) -> String {
    if jam.owner.name.is_empty() { "Jam".to_owned() } else { format!("{}'s Jam", jam.owner.name) }
}

pub fn offer_title(host: Option<&str>) -> String {
    match host {
        Some(h) if !h.is_empty() => format!("Join {h}'s Jam?"),
        _ => "Join this Jam?".to_owned(),
    }
}

impl Model {
    pub fn jam_do(&self, action: Action) {
        self.request(Request::Jam(action));
    }

    pub fn jam_live(&self) -> bool {
        self.jam.as_ref().is_some_and(|j| !j.id.is_empty())
    }

    fn me_member(&self) -> Member {
        match self.me.clone() {
            Some(me) => Member { id: me.id, name: me.name, image: me.image },
            None => Member { id: String::new(), name: String::new(), image: None },
        }
    }

    fn jam_pending(&mut self, jam: Jam, action: Action) {
        self.jam = Some(jam);
        self.jam_error = None;
        self.held.set_paused(true);
        self.jam_do(action);
    }

    pub fn start_jam(&mut self, then_add: Option<String>) {
        if self.jam_live() {
            if let Some(uri) = then_add {
                self.jam_do(Action::Add(uri));
            }
            return;
        }
        if self.jam.is_some() {
            return;
        }
        self.jam_then_add = then_add;
        let me = self.me_member();
        let jam = Jam {
            id: String::new(),
            join_token: String::new(),
            owner: me.clone(),
            members: vec![me],
            is_host: true,
            others_can_control: true,
        };
        self.jam_pending(jam, Action::Start);
    }

    pub fn join_offer(&mut self, mode: Mode) {
        let Some((token, host)) = self.jam_offer.take() else { return };
        let owner = Member { id: String::new(), name: host.unwrap_or_default(), image: None };
        let jam = Jam {
            id: String::new(),
            join_token: token.clone(),
            owner: owner.clone(),
            members: vec![owner, self.me_member()],
            is_host: false,
            others_can_control: true,
        };
        self.jam_then_add = None;
        self.jam_pending(jam, Action::Join(JamLink::Token(token), mode));
    }

    pub fn leave_jam(&mut self) {
        if self.jam.take().is_some() {
            self.held.set_paused(false);
            self.jam_then_add = None;
            self.jam_do(Action::Leave);
        }
    }

    pub fn set_jam_control(&mut self, allowed: bool) {
        if let Some(j) = &mut self.jam {
            j.others_can_control = allowed;
            self.jam_do(Action::SetOthersControl(allowed));
        }
    }

    pub fn kick_from_jam(&mut self, member: &str) {
        if let Some(j) = &mut self.jam {
            j.members.retain(|m| m.id != member);
            self.jam_do(Action::Kick(member.to_owned()));
        }
    }

    pub fn jam_invite(&mut self) -> Option<String> {
        let token = self.jam.as_ref().map(|j| j.join_token.clone()).filter(|t| !t.is_empty())?;
        let link = api::link(&token);
        self.jam_links_seen.insert(link.clone());
        Some(link)
    }

    pub fn check_clipboard(&mut self, text: &str) {
        let text = text.trim();
        let Some(link) = api::parse_link(text) else { return };
        if !self.signed_in() || !self.jam_links_seen.insert(text.to_owned()) {
            return;
        }
        if let JamLink::Token(t) = &link
            && self.jam.as_ref().is_some_and(|j| &j.join_token == t)
        {
            return;
        }
        self.jam_do(Action::Look(link));
    }

    pub(super) fn jam_offered(&mut self, token: String, host: Option<String>) {
        if !self.jam.as_ref().is_some_and(|j| j.join_token == token) {
            self.jam_offer = Some((token, host));
            self.open_devices();
        }
    }

    pub(super) fn jam_arrived(&mut self, jam: Option<Jam>) {
        let started = jam.as_ref().is_some_and(|j| !j.id.is_empty()) && !self.jam_live();
        self.held.set_paused(jam.is_some());
        self.jam = jam;
        self.jam_error = None;
        self.jam_signing_in = false;
        if self.jam.is_none() {
            self.jam_then_add = None;
        } else if started && let Some(uri) = self.jam_then_add.take() {
            self.jam_do(Action::Add(uri));
        }
    }

    pub fn open_devices(&mut self) {
        if !self.devices_open {
            self.toggle_devices();
        }
    }
}

const STACK_MAX: usize = 5;
const LIST_MAX: f32 = 168.;

pub fn people(n: usize) -> String {
    if n == 1 { "1 person".to_owned() } else { format!("{n} people") }
}

fn face(member: &Member, image: Option<std::sync::Arc<gpui::Image>>, size: f32) -> AnyElement {
    match image {
        Some(i) => art(Some(i), px(size), px(size / 2.)),
        None => {
            let initial: String = member.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            div()
                .size(px(size))
                .flex_none()
                .rounded_full()
                .bg(theme::selected())
                .flex()
                .items_center()
                .justify_center()
                .child(label(initial, size * 0.45, FontWeight::BOLD, theme::text()))
                .into_any_element()
        }
    }
}

fn round(id: impl Into<gpui::ElementId>, name: &str, size: f32, color: gpui::Rgba) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(theme::raised()))
        .child(icon(name, size * 0.5, color))
}

fn small(id: &'static str, text: &str, primary: bool) -> gpui::Stateful<gpui::Div> {
    super::dialog::button(id, text, primary).h(px(32.)).px(px(14.)).text_size(px(13.)).flex_none()
}

fn act(model: &Entity<Model>, f: impl Fn(&mut Model) + 'static) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static {
    let model = model.clone();
    move |_, _, cx| {
        model.update(cx, |m, cx| {
            f(m);
            cx.notify();
        })
    }
}

fn row() -> gpui::Div {
    div().flex().items_center().gap(px(8.))
}

fn stack(faces: &[(Member, Option<std::sync::Arc<gpui::Image>>)]) -> gpui::Div {
    let extra = faces.len().saturating_sub(STACK_MAX);
    let ring = |el: AnyElement, i: usize| {
        div().flex_none().rounded_full().border_2().border_color(theme::bar()).when(i > 0, |d| d.ml(px(-8.))).child(el)
    };
    let shown = faces.iter().take(STACK_MAX).enumerate().map(|(i, (m, img))| ring(face(m, img.clone(), 24.), i));
    let more = (extra > 0).then(|| {
        let bubble = div()
            .size(px(24.))
            .rounded_full()
            .bg(theme::selected())
            .flex()
            .items_center()
            .justify_center()
            .child(label(format!("+{extra}"), 11., FontWeight::BOLD, theme::text()));
        ring(bubble.into_any_element(), STACK_MAX)
    });
    div().flex().flex_none().items_center().children(shown).children(more)
}

fn running(model: &Entity<Model>, jam: Jam, cx: &mut App) -> gpui::Div {
    let m = model.read(cx);
    let (error, signing, live, open) = (m.jam_error.clone(), m.jam_signing_in, m.jam_live(), m.jam_people_open);
    let me = m.me.as_ref().map(|me| me.id.clone()).unwrap_or_default();
    let faces: Vec<_> = model.update(cx, |m, _| jam.members.iter().map(|x| (x.clone(), m.cover(x.image.as_deref()))).collect());

    let invite = {
        let model = model.clone();
        round("jam-invite", "invite", 32., if live { theme::text() } else { theme::text_3() }).tooltip(super::tip("Copy invite link")).when(live, |d| {
            d.on_click(move |_, _, cx| {
                if let Some(link) = model.update(cx, |m, _| m.jam_invite()) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                    model.update(cx, |m, cx| m.show_notice("Invite link copied".into(), cx));
                }
            })
        })
    };
    let leave = round("jam-leave", "leave", 32., theme::text_2())
        .tooltip(super::tip(if jam.is_host { "End the Jam" } else { "Leave the Jam" }))
        .on_click(act(model, |m| m.leave_jam()));

    let summary = div()
        .id("jam-people")
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .py(px(2.))
        .rounded_full()
        .cursor_pointer()
        .child(stack(&faces))
        .child(label(people(faces.len()), 13., FontWeight::NORMAL, theme::text_2()))
        .child(icon(if open { "chevron-up" } else { "chevron-down" }, 14., theme::text_2()))
        .on_click(act(model, |m| m.jam_people_open = !m.jam_people_open));

    let list = open.then(|| {
        div().id("jam-list").max_h(px(LIST_MAX)).overflow_y_scroll().flex().flex_col().children(faces.iter().enumerate().map(|(i, (member, image))| {
            let host = member.id == jam.owner.id || (i == 0 && member.id.is_empty());
            let kick = (jam.is_host && live && !host && member.id != me).then(|| {
                let id = member.id.clone();
                round(("jam-remove", i), "close", 24., theme::text_2()).tooltip(super::tip("Remove from the Jam")).on_click(act(model, move |m| m.kick_from_jam(&id)))
            });
            row()
                .py(px(4.))
                .child(face(member, image.clone(), 24.))
                .child(div().flex_1().min_w_0().child(label(member.name.clone(), 13., FontWeight::SEMIBOLD, theme::text())))
                .children(kick)
        }))
    });

    let on = jam.others_can_control;
    let control = jam.is_host.then(|| {
        row()
            .justify_between()
            .child(div().flex_1().min_w_0().child(label("Others can change what's playing", 13., FontWeight::NORMAL, theme::text_2())))
            .child(super::switch("jam-control", on).on_click(act(model, move |m| m.set_jam_control(!on))))
    });
    let note = if signing { Some("Finish signing in to Spotify in your browser.".to_owned()) } else { error };
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(row().child(div().flex_1().min_w_0().child(label(title(&jam), 14., FontWeight::BOLD, theme::text()))).child(invite).child(leave))
        .child(summary)
        .children(list)
        .children(control)
        .children(note.map(|n| label(n, 12., FontWeight::NORMAL, theme::text_2())))
}

fn offered(model: &Entity<Model>, host: Option<String>) -> gpui::Div {
    let pick = |id: &'static str, text: &str, primary: bool, mode: Mode| small(id, text, primary).on_click(act(model, move |m| m.join_offer(mode)));
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            row()
                .items_start()
                .child(div().flex_1().min_w_0().child(label(offer_title(host.as_deref()), 14., FontWeight::BOLD, theme::text())))
                .child(
                    div()
                        .id("jam-not-now")
                        .size(px(24.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::raised()))
                        .child(icon("close", 14., theme::text_2()))
                        .on_click(act(model, |m| m.jam_offer = None)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .child(pick("jam-listen", "Listen here", true, Mode::ListenHere))
                .child(pick("jam-control-only", "Control only", false, Mode::ControlOnly)),
        )
}

pub fn section(model: &Entity<Model>, height: std::rc::Rc<std::cell::Cell<f32>>, cx: &mut App) -> Option<AnyElement> {
    let watched = model.entity_id();
    let m = model.read(cx);
    if !m.signed_in() {
        height.set(0.);
        return None;
    }
    let body = match (m.jam_offer.clone(), m.jam.clone()) {
        (Some((_, host)), _) => offered(model, host),
        (None, Some(jam)) => running(model, jam, cx),
        (None, None) => row().child(small("jam-start", "Start a Jam", true).on_click(act(model, |m| m.start_jam(None)))),
    };
    Some(
        div()
            .flex_none()
            .pt(px(12.))
            .mt(px(8.))
            .border_t_1()
            .border_color(gpui::rgba(0xffffff14))
            .child(body)
            .on_children_prepainted(move |bounds, _, cx| {
                let h = bounds.first().map_or(0., |b| super::zoom::unpx(b.size.height)) + 21.;
                if (height.get() - h).abs() > 0.5 {
                    height.set(h);
                    cx.defer(move |cx| cx.notify(watched));
                }
            })
            .into_any_element(),
    )
}

pub fn bar_pill(model: &Entity<Model>, cx: &App) -> Option<AnyElement> {
    let text = model.read(cx).jam.as_ref().map(title)?;
    let model = model.clone();
    Some(
        div()
            .id("jam-pill")
            .flex_none()
            .h(px(32.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .hover(|s| s.bg(theme::raised()))
            .child(label(text, 13., FontWeight::BOLD, theme::accent()))
            .on_click(move |e, _, cx| {
                model.update(cx, |m, cx| {
                    if !m.just_dismissed(e) {
                        m.toggle_devices();
                        cx.notify();
                    }
                })
            })
            .into_any_element(),
    )
}

pub fn fake(m: &mut Model) {
    let member = |id: &str, name: &str| Member { id: id.into(), name: name.into(), image: None };
    let host = member("u1", "host");
    let jam = Jam {
        id: "s1".into(),
        join_token: "token1".into(),
        owner: host.clone(),
        members: ["guest", "A guest whose display name is long enough to wrap", "ana", "ben", "cem", "dila"]
            .iter()
            .enumerate()
            .map(|(i, n)| member(&format!("u{}", i + 2), n))
            .fold(vec![host], |mut v, x| {
                v.push(x);
                v
            }),
        is_host: true,
        others_can_control: true,
    };
    m.jam_arrived(Some(jam));
    m.jam_error = Some("Spotify did not answer. Check your connection.".into());
    m.playback.signed_in = Some(true);
    m.open_devices();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> (Model, async_channel::Receiver<Request>) {
        let (tx, rx) = async_channel::unbounded();
        let mut m = Model::new(tx);
        m.playback.signed_in = Some(true);
        (m, rx)
    }

    fn actions(rx: &async_channel::Receiver<Request>) -> Vec<String> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|r| match r {
                Request::Jam(a) => Some(format!("{a:?}")),
                _ => None,
            })
            .collect()
    }

    fn live(token: &str) -> Jam {
        let host = Member { id: "u1".into(), name: "host".into(), image: None };
        Jam { id: "s1".into(), join_token: token.into(), owner: host.clone(), members: vec![host], is_host: true, others_can_control: true }
    }

    #[test]
    fn a_copied_jam_link_is_looked_up_once() {
        let (mut m, rx) = model();
        m.check_clipboard("a song");
        m.check_clipboard(" https://open.spotify.com/socialsession/abc ");
        m.check_clipboard("https://open.spotify.com/socialsession/abc");
        assert_eq!(actions(&rx), [r#"Look(Token("abc"))"#]);
        m.playback.signed_in = Some(false);
        m.check_clipboard("https://spotify.link/x");
        assert!(actions(&rx).is_empty());
    }

    #[test]
    fn a_lone_song_plays_in_its_radio_and_a_late_answer_is_dropped() {
        let plays = |rx: &async_channel::Receiver<Request>| -> Vec<String> {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter_map(|r| match r {
                    Request::PlayIn { context, uris, track, .. } => Some(format!("{context:?} {uris:?} {track}")),
                    Request::Jam(a) => Some(format!("{a:?}")),
                    _ => None,
                })
                .collect()
        };
        let (mut m, rx) = model();
        m.prefs.autoplay_off = false;
        m.prefs.radio_asked = true;
        m.play_in(None, vec!["t:a".into()], "t:a".into());
        m.play_in(None, vec!["t:b".into()], "t:b".into());
        assert_eq!(plays(&rx), [r#"Radio("t:a", false)"#, r#"Radio("t:b", false)"#]);
        m.radio_arrived("t:a".into(), Some("p:a".into()));
        assert!(plays(&rx).is_empty());
        m.radio_arrived("t:b".into(), Some("p:b".into()));
        assert_eq!(plays(&rx), [r#"Some("p:b") [] t:b"#]);
        m.play_in(None, vec!["t:c".into()], "t:c".into());
        m.radio_arrived("t:c".into(), None);
        assert_eq!(plays(&rx), [r#"Radio("t:c", false)"#, r#"None ["t:c"] t:c"#]);
        m.play_in(None, vec!["t:a".into(), "t:b".into()], "t:b".into());
        assert_eq!(plays(&rx), [r#"None ["t:a", "t:b"] t:b"#]);
        m.prefs.autoplay_off = true;
        m.play_in(None, vec!["t:d".into()], "t:d".into());
        assert_eq!(plays(&rx), [r#"None ["t:d"] t:d"#]);
    }

    #[test]
    fn the_own_invite_link_never_prompts() {
        let (mut m, rx) = model();
        m.jam_arrived(Some(live("tok")));
        let link = m.jam_invite().unwrap();
        m.check_clipboard(&link);
        m.jam_offered("tok".into(), None);
        assert!(actions(&rx).is_empty());
        assert!(m.jam_offer.is_none());
        m.jam_offered("other".into(), Some("friend".into()));
        assert_eq!(m.jam_offer, Some(("other".into(), Some("friend".into()))));
    }

    #[test]
    fn starting_shows_the_jam_at_once_and_a_refusal_takes_it_back() {
        let (mut m, rx) = model();
        m.start_jam(Some("spotify:track:1".into()));
        assert!(m.jam.is_some() && !m.jam_live());
        assert_eq!(m.jam_invite(), None);
        m.jam_arrived(None);
        assert!(m.jam.is_none());
        m.start_jam(Some("spotify:track:2".into()));
        m.jam_arrived(Some(live("tok")));
        assert_eq!(actions(&rx), ["Start", "Start", r#"Add("spotify:track:2")"#]);
    }

    #[test]
    fn the_held_queue_rests_while_a_jam_runs() {
        let (mut m, _rx) = model();
        m.jam_arrived(Some(live("tok")));
        let held = crate::queue::Held { uri: "spotify:track:9".into(), name: String::new(), artists: String::new(), cover: None };
        m.queue_add(held.clone());
        assert!(m.held.items().is_empty());
        m.leave_jam();
        assert!(m.jam.is_none());
        m.held.push(held);
        assert_eq!(m.held.for_skip(None, 0.).as_deref(), Some("spotify:track:9"));
    }

    #[test]
    fn titles_name_the_host_when_known() {
        assert_eq!(title(&live("t")), "host's Jam");
        assert_eq!(offer_title(Some("ana")), "Join ana's Jam?");
        assert_eq!(offer_title(None), "Join this Jam?");
    }
}
