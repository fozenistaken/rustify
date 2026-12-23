use anyhow::{Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use librespot_core::authentication::Credentials;
use librespot_core::config::SessionConfig;
use librespot_core::error::ErrorKind;
use librespot_core::session::Session;

use crate::secrets;
use crate::web_api::auth::{Leg, SPOTIFY, open_browser};

const KEY: &str = "jam";
const LISTEN_ADDR: &str = "127.0.0.1:5588";
const SCOPES: [&str; 3] = ["streaming", "user-read-playback-state", "user-modify-playback-state"];
const STORED_SPOTIFY_CREDENTIALS: i32 = 1;

fn reusable(username: String, auth_data: &[u8]) -> Result<Credentials> {
    Ok(serde_json::from_value(serde_json::json!({
        "username": username,
        "auth_type": STORED_SPOTIFY_CREDENTIALS,
        "auth_data": STANDARD.encode(auth_data),
    }))?)
}

async fn connect(credentials: Credentials) -> Result<Session, librespot_core::Error> {
    let session = Session::new(SessionConfig::default(), None);
    session.connect(credentials, false).await?;
    Ok(session)
}

pub fn leg() -> Result<Leg> {
    Leg::bind(&SPOTIFY, LISTEN_ADDR, &SessionConfig::default().client_id, &SCOPES.join(" "))
}

pub async fn finish(http: &reqwest::Client, leg: Leg) -> Result<Session> {
    let access = leg.finish(http, None).await?.access;
    let session = connect(Credentials::with_access_token(access)).await?;
    let credentials = reusable(session.username(), &session.auth_data())?;
    secrets::store(KEY, &serde_json::to_string(&credentials)?)?;
    Ok(session)
}

pub fn saved() -> Option<Credentials> {
    serde_json::from_str(&secrets::load(KEY)?).ok()
}

pub async fn session(interactive: bool) -> Result<Session> {
    if let Some(stored) = saved() {
        match connect(stored).await {
            Ok(session) => return Ok(session),
            Err(e) if interactive && e.kind == ErrorKind::PermissionDenied => {}
            Err(e) => return Err(e.into()),
        }
    }
    if !interactive {
        bail!("Jam needs a second Spotify sign-in");
    }
    let leg = leg()?;
    open_browser(leg.url())?;
    finish(&reqwest::Client::new(), leg).await
}

pub fn has_credentials() -> bool {
    secrets::load(KEY).is_some()
}

pub fn forget() {
    secrets::delete(KEY);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_credentials_round_trip() {
        let creds = reusable("user".into(), &[0, 1, 255]).unwrap();
        assert_eq!(creds.username.as_deref(), Some("user"));
        assert_eq!(creds.auth_data, [0, 1, 255]);
        let text = serde_json::to_string(&creds).unwrap();
        assert_eq!(serde_json::from_str::<Credentials>(&text).unwrap(), creds);
    }
}
