pub mod auth;
pub mod library;
pub mod player;

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use reqwest::{Method, StatusCode};
use tokio::sync::Mutex;

use crate::secrets;
use auth::{RefreshError, Tokens};

const API: &str = "https://api.spotify.com/v1";

#[derive(Clone)]
pub struct WebApi {
    http: reqwest::Client,
    tokens: Arc<Mutex<Option<Tokens>>>,
    blocked: Arc<std::sync::Mutex<Option<Instant>>>,
    next_slot: Arc<std::sync::Mutex<Option<Instant>>>,
    device: Arc<std::sync::Mutex<Option<String>>>,
}

const GAP: Duration = Duration::from_millis(120);

pub(crate) fn offline() -> bool {
    static OFFLINE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFFLINE.get_or_init(|| std::env::var_os("RUSTIFY_OFFLINE").is_some_and(|v| v == "1"))
}

fn take_slot(next: &mut Option<Instant>, now: Instant) -> Duration {
    let at = next.map_or(now, |n| n.max(now));
    *next = Some(at + GAP);
    at - now
}

const SHORT_WAIT: u64 = 10;

fn wait_text(left: Duration) -> String {
    let mins = left.as_secs().div_ceil(60);
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

impl WebApi {
    pub fn new(http: reqwest::Client) -> Self {
        secrets::delete(auth::OLD_REFRESH_SECRET);
        let tokens = secrets::load(auth::REFRESH_SECRET)
            .map(|refresh| Tokens { access: String::new(), refresh, expires_at: 0 });
        Self { http, tokens: Arc::new(Mutex::new(tokens)), blocked: Arc::default(), next_slot: Arc::default(), device: Arc::default() }
    }

    pub async fn sign_in(&self, jam_url: Option<String>) -> Result<()> {
        let leg = auth::library_leg()?;
        auth::open_browser(leg.url())?;
        let t = leg.finish(&self.http, jam_url).await?;
        secrets::store(auth::REFRESH_SECRET, &t.refresh)?;
        *self.tokens.lock().await = Some(t);
        Ok(())
    }

    async fn access(&self, force: bool) -> Result<String> {
        let mut guard = self.tokens.lock().await;
        let (Some(t), Some(client_id)) = (guard.as_ref(), auth::client_id()) else { bail!("signed out") };
        if !force && t.fresh(auth::now_secs()) {
            return Ok(t.access.clone());
        }
        match auth::refresh(&self.http, &client_id, t).await {
            Ok(new) => {
                if new.refresh != t.refresh {
                    secrets::store(auth::REFRESH_SECRET, &new.refresh)?;
                }
                let access = new.access.clone();
                *guard = Some(new);
                Ok(access)
            }
            Err(RefreshError::Refused) => {
                *guard = None;
                secrets::delete(auth::REFRESH_SECRET);
                bail!("signed out")
            }
            Err(RefreshError::Network(e)) => Err(e),
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&serde_json::Value>,
    ) -> Result<reqwest::Response> {
        let mut force = false;
        let mut waited = false;
        if offline() {
            bail!("Offline mode: showing saved data only");
        }
        loop {
            if let Some(until) = *self.blocked.lock().unwrap() {
                let left = until.saturating_duration_since(Instant::now());
                if !left.is_zero() {
                    bail!("Spotify limit reached, try again in {}", wait_text(left));
                }
            }
            let wait = take_slot(&mut self.next_slot.lock().unwrap(), Instant::now());
            tokio::time::sleep(wait).await;
            let token = self.access(force).await?;
            let url = if path.starts_with("https://") { path.to_owned() } else { format!("{API}{path}") };
            let mut req = self.http.request(method.clone(), url).bearer_auth(token).query(query);
            req = match body {
                Some(b) => req.json(b),
                None => req.header(reqwest::header::CONTENT_LENGTH, "0"),
            };
            let res = req.send().await?;
            let wait = res.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).unwrap_or("-");
            eprintln!("web api {:?} {method} {path}: {} retry-after {wait}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs(), res.status());
            match res.status() {
                StatusCode::UNAUTHORIZED if !force => force = true,
                StatusCode::TOO_MANY_REQUESTS => {
                    let secs = res
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(2);
                    eprintln!("web api 429 body: {}", res.text().await.unwrap_or_default());
                    if secs > SHORT_WAIT || waited {
                        let left = Duration::from_secs(secs.max(1));
                        *self.blocked.lock().unwrap() = Some(Instant::now() + left);
                        bail!("Spotify limit reached, try again in {}", wait_text(left));
                    }
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                    waited = true;
                }
                s if s.is_success() => return Ok(res),
                s => bail!("{method} {path}: {s}"),
            }
        }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        Ok(self.call(Method::GET, path, query, None).await?.json().await?)
    }

    pub async fn is_saved(&self, uri: &str) -> Result<bool> {
        let v: Vec<bool> = self.get("/me/library/contains", &[("uris", uri)]).await?;
        v.first().copied().ok_or_else(|| anyhow!("empty answer"))
    }

    pub async fn set_saved(&self, uri: &str, saved: bool) -> Result<()> {
        let method = if saved { Method::PUT } else { Method::DELETE };
        self.call(method, "/me/library", &[("uris", uri)], None).await?;
        Ok(())
    }

    pub async fn sign_out(&self) {
        *self.tokens.lock().await = None;
        secrets::delete(auth::REFRESH_SECRET);
    }

    pub async fn signed_out(&self) -> bool {
        self.tokens.lock().await.is_none() || auth::client_id().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_spaced_by_the_gap() {
        let (mut next, t) = (None, Instant::now());
        assert_eq!(take_slot(&mut next, t), Duration::ZERO);
        assert_eq!(take_slot(&mut next, t), GAP);
        assert_eq!(take_slot(&mut next, t), GAP * 2);
        assert_eq!(take_slot(&mut next, t + GAP * 10), Duration::ZERO);
    }

    #[test]
    fn wait_text_rounds_up_to_minutes() {
        assert_eq!(wait_text(Duration::from_secs(30)), "1 min");
        assert_eq!(wait_text(Duration::from_secs(3600)), "1 h");
        assert_eq!(wait_text(Duration::from_secs(50137)), "13 h 56 min");
    }
}
