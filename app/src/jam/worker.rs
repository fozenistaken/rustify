use std::time::Duration;

use anyhow::{Context as _, Result};

use super::api::{self, Client, Jam, JamLink, Mode};
use super::auth;
use crate::backend::Msg;
use crate::player::soloist::Control;

const POLL: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
pub enum Action {
    Start,
    Join(JamLink, Mode),
    Leave,
    Kick(String),
    SetOthersControl(bool),
    Add(String),
    Look(JamLink),
    Radio(String, bool),
    Forget,
}

const RADIO_WAIT: Duration = Duration::from_secs(3);

impl Action {
    fn may_sign_in(&self) -> bool {
        matches!(self, Action::Start | Action::Join(..))
    }
}

struct Worker {
    client: Option<Client>,
    jam: Option<Jam>,
    poll_failed: bool,
    radios: std::collections::HashMap<String, String>,
    out: async_channel::Sender<Msg>,
    player: async_channel::Sender<Control>,
}

pub async fn run(actions: async_channel::Receiver<Action>, out: async_channel::Sender<Msg>, player: async_channel::Sender<Control>) {
    let mut w = Worker { client: None, jam: None, poll_failed: false, radios: Default::default(), out, player };
    if auth::has_credentials() {
        w.poll().await;
    }
    loop {
        let action = if w.jam.is_some() {
            tokio::select! {
                a = actions.recv() => Some(a),
                _ = tokio::time::sleep(POLL) => None,
            }
        } else {
            Some(actions.recv().await)
        };
        match action {
            Some(Ok(a)) => w.act(a).await,
            Some(Err(_)) => break,
            None => w.poll().await,
        }
    }
}

impl Worker {
    async fn client(&mut self, interactive: bool) -> Result<&Client> {
        if self.client.as_ref().is_none_or(Client::is_invalid) {
            let first = interactive && !auth::has_credentials();
            if first {
                let _ = self.out.send(Msg::JamSignIn).await;
            }
            let session = auth::session(interactive).await?;
            if first {
                let _ = self.player.send(Control::SignIn).await;
            }
            self.client = Some(Client::new(session)?);
        }
        Ok(self.client.as_ref().expect("client was just set"))
    }

    async fn show(&mut self, jam: Option<Jam>) {
        if jam != self.jam {
            self.jam = jam.clone();
            let _ = self.out.send(Msg::Jam(jam)).await;
        }
    }

    async fn poll(&mut self) {
        let res = match self.client(false).await {
            Ok(c) => c.current().await,
            Err(e) => Err(e),
        };
        match res {
            Ok(jam) => {
                self.poll_failed = false;
                self.show(jam).await;
            }
            Err(e) if self.jam.is_some() && !self.poll_failed => {
                self.poll_failed = true;
                let _ = self.out.send(Msg::JamFailed(e.to_string())).await;
            }
            Err(_) => {}
        }
    }

    async fn look(&mut self, link: JamLink) -> Result<(String, Option<String>)> {
        let token = api::token(link).await?;
        let host = match auth::has_credentials() {
            true => match self.client(false).await {
                Ok(c) => c.info(&token).await.ok().map(|m| m.name),
                Err(_) => None,
            },
            false => None,
        };
        Ok((token, host))
    }

    async fn radio(&mut self, track: &str) -> Option<String> {
        if let Some(playlist) = self.radios.get(track) {
            return Some(playlist.clone());
        }
        if !auth::has_credentials() {
            return None;
        }
        let c = self.client(false).await.ok()?;
        let playlist = tokio::time::timeout(RADIO_WAIT, c.radio(track)).await.ok()?.ok()?;
        self.radios.insert(track.to_owned(), playlist.clone());
        Some(playlist)
    }

    async fn sign_in_for_radio(&mut self) {
        if let Err(e) = self.client(true).await {
            let _ = self.out.send(Msg::Notice(format!("Autoplay needs a Spotify sign-in: {e}"))).await;
        }
        let _ = self.out.send(Msg::Jam(self.jam.clone())).await;
    }

    async fn act(&mut self, action: Action) {
        match action {
            Action::Forget => {
                self.client = None;
                self.show(None).await;
                return;
            }
            Action::Look(link) => {
                if let Ok((token, host)) = self.look(link).await {
                    let _ = self.out.send(Msg::JamOffer(token, host)).await;
                }
                return;
            }
            Action::Radio(track, sign_in) => {
                let playlist = self.radio(&track).await;
                let _ = self.out.send(Msg::Radio(track, playlist)).await;
                if sign_in && !auth::has_credentials() {
                    self.sign_in_for_radio().await;
                }
                return;
            }
            _ => {}
        }
        let jam = self.jam.clone();
        let res = match self.client(action.may_sign_in()).await {
            Ok(c) => perform(c, action, jam.as_ref()).await,
            Err(e) => Err(e),
        };
        match res {
            Ok(jam) => self.show(jam).await,
            Err(e) => {
                let _ = self.out.send(Msg::Jam(self.jam.clone())).await;
                let _ = self.out.send(Msg::JamFailed(e.to_string())).await;
            }
        }
    }
}

async fn perform(c: &Client, action: Action, jam: Option<&Jam>) -> Result<Option<Jam>> {
    let id = || jam.map(|j| j.id.as_str()).context("There is no Jam");
    match action {
        Action::Start => c.start().await.map(Some),
        Action::Join(link, mode) => {
            c.join(&api::token(link).await?, mode).await?;
            c.current().await
        }
        Action::Leave => {
            c.leave(id()?).await?;
            Ok(None)
        }
        Action::Kick(member) => {
            c.kick(id()?, &member).await?;
            c.current().await
        }
        Action::SetOthersControl(allowed) => {
            c.set_others_control(allowed).await?;
            c.current().await
        }
        Action::Add(uri) => {
            c.add_to_queue(id()?, &uri).await?;
            Ok(jam.cloned())
        }
        Action::Look(_) | Action::Radio(..) | Action::Forget => Ok(jam.cloned()),
    }
}
