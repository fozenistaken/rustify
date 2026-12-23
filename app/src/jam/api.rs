use anyhow::{Context as _, Result};
use http::Method;
use librespot_core::error::ErrorKind;
use librespot_core::session::Session;
use serde::Deserialize;

use crate::player::soloist;

const INVITE: &str = "https://open.spotify.com/socialsession/";
const SHORT_LINK: &str = "https://spotify.link/";

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Jam {
    pub id: String,
    pub join_token: String,
    pub owner: Member,
    pub members: Vec<Member>,
    pub is_host: bool,
    pub others_can_control: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum JamLink {
    Token(String),
    Short(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    ListenHere,
    ControlOnly,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawSession {
    session_id: String,
    join_session_token: String,
    session_owner_id: String,
    session_members: Vec<RawMember>,
    is_session_owner: bool,
    queue_only_mode: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawMember {
    id: String,
    username: String,
    display_name: String,
    image_url: String,
}

fn web_image(url: String) -> Option<String> {
    match url.strip_prefix("spotify:image:") {
        Some(id) => Some(format!("https://i.scdn.co/image/{id}")),
        None => (!url.is_empty()).then_some(url),
    }
}

fn member(raw: RawMember) -> Member {
    let name = [raw.display_name, raw.username].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| raw.id.clone());
    Member { id: raw.id, name, image: web_image(raw.image_url) }
}

fn parse_session(body: &[u8]) -> Result<Jam> {
    let raw: RawSession = serde_json::from_slice(body).context("Spotify sent an unreadable Jam")?;
    let members: Vec<Member> = raw.session_members.into_iter().map(member).collect();
    let owner_id = raw.session_owner_id;
    let owner = members
        .iter()
        .find(|m| m.id == owner_id)
        .cloned()
        .unwrap_or_else(|| Member { id: owner_id.clone(), name: owner_id, image: None });
    Ok(Jam {
        id: raw.session_id,
        join_token: raw.join_session_token,
        owner,
        members,
        is_host: raw.is_session_owner,
        others_can_control: !raw.queue_only_mode,
    })
}

pub fn link(join_token: &str) -> String {
    format!("{INVITE}{join_token}")
}

fn leading_token(text: &str) -> Option<String> {
    let token = text.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    (!token.is_empty()).then(|| token.to_owned())
}

fn token_in_page(page: &str) -> Option<String> {
    leading_token(page.split_once("socialsession/")?.1)
}

fn radio_playlist(body: &[u8]) -> Option<String> {
    fn find(v: &serde_json::Value) -> Option<String> {
        match v {
            serde_json::Value::String(s) if s.starts_with("spotify:playlist:") => Some(s.clone()),
            serde_json::Value::Array(a) => a.iter().find_map(find),
            serde_json::Value::Object(o) => o.values().find_map(find),
            _ => None,
        }
    }
    find(&serde_json::from_slice(body).ok()?)
}

pub fn parse_link(text: &str) -> Option<JamLink> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix(INVITE) {
        return leading_token(rest).map(JamLink::Token);
    }
    let code = text.strip_prefix(SHORT_LINK)?;
    (!code.is_empty() && !text.contains(char::is_whitespace)).then(|| JamLink::Short(text.to_owned()))
}

pub async fn token(link: JamLink) -> Result<String> {
    match link {
        JamLink::Token(t) => Ok(t),
        JamLink::Short(url) => {
            let page = reqwest::get(&url).await?.error_for_status()?.text().await?;
            token_in_page(&page).context("That link is not a Jam invite")
        }
    }
}

pub struct Client {
    session: Session,
    device: String,
}

impl Client {
    pub fn new(session: Session) -> Result<Self> {
        let device = std::fs::read_to_string(soloist::data_dir().join(".device_id"))
            .context("Rustify's player has no device id yet")?
            .trim()
            .to_owned();
        Ok(Self { session, device })
    }

    pub fn is_invalid(&self) -> bool {
        self.session.is_invalid()
    }

    async fn send(&self, method: Method, path: &str, body: Option<&str>) -> Result<Vec<u8>, librespot_core::Error> {
        let endpoint = format!("/social-connect/{path}");
        Ok(self.session.spclient().request_as_json(&method, &endpoint, None, body).await?.to_vec())
    }

    pub async fn start(&self) -> Result<Jam> {
        let path = format!("v2/sessions/current_or_new?activate=true&local_device_id={}&type=REMOTE", self.device);
        parse_session(&self.send(Method::GET, &path, None).await?)
    }

    pub async fn current(&self) -> Result<Option<Jam>> {
        match self.send(Method::GET, "v2/sessions/current?alt=json", None).await {
            Ok(body) => parse_session(&body).map(Some),
            Err(e) if e.kind == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub async fn info(&self, token: &str) -> Result<Member> {
        let path = format!("v2/sessions/info/{token}?alt=json");
        Ok(parse_session(&self.send(Method::GET, &path, None).await?)?.owner)
    }

    pub async fn join(&self, token: &str, mode: Mode) -> Result<()> {
        let control = match mode {
            Mode::ListenHere => "listen_and_control",
            Mode::ControlOnly => "control",
        };
        let path = format!(
            "v2/sessions/join/{token}?playback_control={control}&join_type=deeplinking&local_device_id={}",
            self.device
        );
        self.send(Method::POST, &path, Some("{}")).await?;
        Ok(())
    }

    pub async fn leave(&self, id: &str) -> Result<()> {
        self.send(Method::POST, &format!("v3/sessions/{id}/leave?alt=json"), Some("{}")).await?;
        Ok(())
    }

    pub async fn kick(&self, id: &str, member: &str) -> Result<()> {
        self.send(Method::POST, &format!("v3/sessions/{id}/member/{member}/kick?alt=json"), None).await?;
        Ok(())
    }

    pub async fn set_others_control(&self, allowed: bool) -> Result<()> {
        let queue_only = if allowed { "disabled" } else { "enabled" };
        let path = format!("v2/sessions/current/queue_only_mode/{queue_only}?alt=json");
        self.send(Method::PUT, &path, None).await?;
        Ok(())
    }

    pub async fn radio(&self, track: &str) -> Result<String> {
        let endpoint = format!("/inspiredby-mix/v2/seed_to_playlist/{track}?response-format=json");
        let body = self.session.spclient().request_as_json(&Method::GET, &endpoint, None, None).await?;
        radio_playlist(&body).context("Spotify has no radio for this song")
    }

    pub async fn add_to_queue(&self, id: &str, uri: &str) -> Result<()> {
        let mut intent = [0u8; 16];
        getrandom::fill(&mut intent).map_err(|e| anyhow::anyhow!("random: {e}"))?;
        let body = serde_json::json!({
            "command": { "endpoint": "add_to_queue", "track": { "uri": uri } },
            "connection_type": "wlan",
            "intent_id": format!("{:032x}", u128::from_be_bytes(intent)),
        });
        let path = format!("v2/sessions/{id}/commands/from/{}?alt=json", self.device);
        self.send(Method::POST, &path, Some(&body.to_string())).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_fixture() {
        let jam = parse_session(include_bytes!("fixtures/host_with_guest.json")).unwrap();
        assert_eq!(jam.id, "9b18bc7ab7295e88a997ae6dd9156665");
        assert_eq!(jam.join_token, "token2");
        assert_eq!(jam.owner.name, "host");
        assert_eq!(jam.owner.image.as_deref(), Some("https://i.scdn.co/image/img1"));
        assert_eq!(jam.members.len(), 2);
        assert!(jam.is_host);
        assert!(jam.others_can_control);

        let joined = parse_session(include_bytes!("fixtures/guest.json")).unwrap();
        assert_eq!(joined.owner.id, "user1");
        assert_eq!(joined.owner.name, "guest");
        assert!(!joined.is_host);
    }

    #[test]
    fn queue_only_mode_stops_others_from_controlling() {
        let jam = parse_session(br#"{"session_id":"a","session_owner_id":"u","queue_only_mode":true}"#).unwrap();
        assert!(!jam.others_can_control);
        assert_eq!(jam.owner.name, "u");
    }

    #[test]
    fn member_images_become_web_addresses() {
        assert_eq!(web_image("spotify:image:ab12".into()).as_deref(), Some("https://i.scdn.co/image/ab12"));
        assert_eq!(web_image("https://i.scdn.co/image/x".into()).as_deref(), Some("https://i.scdn.co/image/x"));
        assert_eq!(web_image(String::new()), None);
    }

    #[test]
    fn jam_links_parse_and_others_do_not() {
        assert_eq!(parse_link("https://open.spotify.com/socialsession/abc?si=1"), Some(JamLink::Token("abc".into())));
        assert_eq!(parse_link(" https://spotify.link/xYz\n"), Some(JamLink::Short("https://spotify.link/xYz".into())));
        for other in [
            "https://open.spotify.com/track/1",
            "https://open.spotify.com/track/1?x=socialsession/abc",
            "https://open.spotify.com/socialsession/",
            "https://spotify.link/",
            "https://spotify.link/xYz and more",
            "hello",
        ] {
            assert_eq!(parse_link(other), None, "{other}");
        }
    }

    #[test]
    fn short_link_pages_carry_the_token() {
        let page = r#"<a href="https://open.spotify.com/socialsession/Ab12?si=9">"#;
        assert_eq!(token_in_page(page).as_deref(), Some("Ab12"));
        assert_eq!(token_in_page("<html>a song</html>"), None);
    }

    #[test]
    fn radio_answer_gives_its_playlist() {
        let body = br#"{"mediaItems":[{"uri":"spotify:playlist:37i9dQZF1E8abc"}]}"#;
        assert_eq!(radio_playlist(body).as_deref(), Some("spotify:playlist:37i9dQZF1E8abc"));
        assert_eq!(radio_playlist(br#"{"mediaItems":[]}"#), None);
        assert_eq!(radio_playlist(b"not json"), None);
    }

    #[test]
    fn link_builds_long_form() {
        assert_eq!(link("abc"), "https://open.spotify.com/socialsession/abc");
    }
}
