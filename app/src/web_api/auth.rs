use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const CLIENT_ID_VAR: &str = "RUSTIFY_CLIENT_ID";
pub const REDIRECT_URI: &str = "http://127.0.0.1:8989/login";
const LISTEN_ADDR: &str = "127.0.0.1:8989";
const AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const SCOPES: &str = "user-read-private user-read-email user-read-playback-state user-modify-playback-state \
user-library-read user-library-modify playlist-read-private playlist-modify-private playlist-modify-public \
user-read-recently-played user-follow-read user-follow-modify user-top-read playlist-read-collaborative";
pub const REFRESH_SECRET: &str = "spotify-refresh-token-v2";
pub const OLD_REFRESH_SECRET: &str = "spotify-refresh-token";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
pub const SIGN_IN_RESTARTED: &str = "Sign-in restarted";
const RESTART_PATH: &str = "/login?restart=1";

#[derive(Clone, Debug)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    pub expires_at: u64,
}

impl Tokens {
    pub fn fresh(&self, now: u64) -> bool {
        now + 60 < self.expires_at
    }
}

#[derive(Debug)]
pub enum RefreshError {
    Refused,
    Network(anyhow::Error),
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub fn parse_client_id(text: &str) -> Option<String> {
    let id = text.trim();
    (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
}

fn pick_client_id(env: Option<String>, saved: Option<String>) -> Option<String> {
    env.as_deref().and_then(parse_client_id).or_else(|| saved.as_deref().and_then(parse_client_id))
}

pub fn client_id() -> Option<String> {
    pick_client_id(std::env::var(CLIENT_ID_VAR).ok(), crate::store::Prefs::load().client_id)
}

pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub struct Provider<'a> {
    pub authorize: &'a str,
    pub token: &'a str,
}

pub const SPOTIFY: Provider<'static> = Provider { authorize: AUTHORIZE_URL, token: TOKEN_URL };

fn authorize_url(base: &str, client_id: &str, redirect: &str, scopes: &str, challenge: &str, state: &str) -> String {
    let q = |s: &str| urlencoding::encode(s).into_owned();
    format!(
        "{base}?client_id={}&response_type=code&redirect_uri={}&code_challenge_method=S256&code_challenge={}&state={}&scope={}",
        q(client_id),
        q(redirect),
        q(challenge),
        q(state),
        q(scopes)
    )
}

fn random_token(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| anyhow!("random: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

fn end_earlier_sign_in(addr: &str) {
    use std::io::{Read as _, Write as _};
    if let Ok(mut stream) = std::net::TcpStream::connect(addr) {
        let _ = stream.write_all(format!("GET {RESTART_PATH} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes());
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let _ = stream.read_to_end(&mut Vec::new());
    }
}

fn bind_login_server(addr: &str) -> Result<tiny_http::Server> {
    tiny_http::Server::http(addr).map_err(|_| {
        let port = addr.rsplit(':').next().unwrap_or_default();
        anyhow!("Port {port} is in use; close the other app and try again")
    })
}

pub fn open_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    let (program, args) = ("rundll32", ["url.dll,FileProtocolHandler", url]);
    #[cfg(target_os = "macos")]
    let (program, args) = ("open", [url]);
    std::process::Command::new(program)
        .args(args)
        .spawn()
        .context("could not open the browser")?;
    Ok(())
}

fn query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| urlencoding::decode(v).map(|s| s.into_owned()).ok()).flatten()
    })
}

fn wait_for_code(server: &tiny_http::Server, state: &str, then: Option<&str>) -> Result<String> {
    let deadline = std::time::Instant::now() + SIGN_IN_TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            bail!("Sign-in timed out");
        }
        let Some(req) = server.recv_timeout(left)? else { continue };
        let url = req.url().to_string();
        if !url.starts_with("/login") {
            let _ = req.respond(tiny_http::Response::empty(404));
            continue;
        }
        if url == RESTART_PATH {
            let _ = req.respond(tiny_http::Response::empty(200));
            bail!(SIGN_IN_RESTARTED);
        }
        let page = |msg: &str| {
            tiny_http::Response::from_string(format!(
                "<!doctype html><meta charset=utf-8><body style=\"background:#000;color:#fff;font:600 20px Segoe UI,system-ui;display:grid;place-items:center;height:90vh\">{msg}"
            ))
            .with_header("Content-Type: text/html; charset=utf-8".parse::<tiny_http::Header>().unwrap())
        };
        if query_param(&url, "state").as_deref() != Some(state) {
            let _ = req.respond(page("Sign-in failed. Try again from Rustify."));
            bail!("Sign-in state did not match");
        }
        if let Some(err) = query_param(&url, "error") {
            let _ = req.respond(page("Cancelled. You can close this tab."));
            bail!("Sign-in refused: {err}");
        }
        let code = query_param(&url, "code").ok_or_else(|| anyhow!("Sign-in returned no code"))?;
        let _ = match then.and_then(|to| tiny_http::Header::from_bytes("Location", to).ok()) {
            Some(location) => req.respond(tiny_http::Response::empty(302).with_header(location)),
            None => req.respond(page("Signed in. You can close this tab.")),
        };
        return Ok(code);
    }
}

fn take_port(addr: &str) -> Result<tiny_http::Server> {
    if let Ok(server) = bind_login_server(addr) {
        return Ok(server);
    }
    end_earlier_sign_in(addr);
    for _ in 0..20 {
        if let Ok(server) = bind_login_server(addr) {
            return Ok(server);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bind_login_server(addr)
}

pub struct Leg {
    server: tiny_http::Server,
    client_id: String,
    redirect: String,
    verifier: String,
    state: String,
    url: String,
    token_url: String,
}

impl Leg {
    pub fn bind(provider: &Provider, listen: &str, client_id: &str, scopes: &str) -> Result<Self> {
        let server = take_port(listen)?;
        let port = server.server_addr().to_ip().context("No local port")?.port();
        let redirect = format!("http://127.0.0.1:{port}/login");
        let verifier = random_token(64)?;
        let state = random_token(16)?;
        let url = authorize_url(provider.authorize, client_id, &redirect, scopes, &pkce_challenge(&verifier), &state);
        Ok(Self { server, client_id: client_id.to_owned(), redirect, verifier, state, url, token_url: provider.token.to_owned() })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub async fn finish(self, http: &reqwest::Client, then: Option<String>) -> Result<Tokens> {
        let Self { server, client_id, redirect, verifier, state, token_url, .. } = self;
        let code = tokio::task::spawn_blocking(move || wait_for_code(&server, &state, then.as_deref())).await??;
        let res = http
            .post(token_url)
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("client_id", client_id.as_str()),
                ("code_verifier", verifier.as_str()),
            ])
            .send()
            .await?;
        if !res.status().is_success() {
            bail!("Token exchange failed: {}", res.status());
        }
        let t: TokenResponse = res.json().await?;
        let refresh = t.refresh_token.ok_or_else(|| anyhow!("No refresh token returned"))?;
        Ok(Tokens { access: t.access_token, refresh, expires_at: now_secs() + t.expires_in })
    }
}

pub fn library_leg() -> Result<Leg> {
    let client_id = client_id().context("Add your Client ID first")?;
    Leg::bind(&SPOTIFY, LISTEN_ADDR, &client_id, SCOPES)
}

pub async fn refresh(http: &reqwest::Client, client_id: &str, tokens: &Tokens) -> Result<Tokens, RefreshError> {
    let res = http
        .post(TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", tokens.refresh.as_str()),
            ("client_id", client_id),
        ])
        .send()
        .await
        .map_err(|e| RefreshError::Network(e.into()))?;
    let status = res.status();
    if status == reqwest::StatusCode::BAD_REQUEST || status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(RefreshError::Refused);
    }
    if !status.is_success() {
        return Err(RefreshError::Network(anyhow!("refresh failed: {status}")));
    }
    let t: TokenResponse = res.json().await.map_err(|e| RefreshError::Network(e.into()))?;
    Ok(Tokens {
        access: t.access_token,
        refresh: t.refresh_token.unwrap_or_else(|| tokens.refresh.clone()),
        expires_at: now_secs() + t.expires_in,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_matches_rfc7636() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    const ID: &str = "0123456789abcdef0123456789ABCDEF";
    const OTHER: &str = "ffffffffffffffffffffffffffffffff";

    #[test]
    fn a_client_id_is_32_hex_characters() {
        assert_eq!(parse_client_id(&format!("  {ID}\n")).as_deref(), Some(ID));
        for bad in ["", "abc123", &ID[1..], &format!("{ID}0"), &format!("g{}", &ID[1..]), &format!("é{}", &ID[2..])] {
            assert_eq!(parse_client_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn client_id_comes_from_the_variable_then_the_saved_one() {
        assert_eq!(pick_client_id(Some(OTHER.into()), Some(ID.into())).as_deref(), Some(OTHER));
        assert_eq!(pick_client_id(Some("  ".into()), Some(ID.into())).as_deref(), Some(ID));
        assert_eq!(pick_client_id(None, Some(ID.into())).as_deref(), Some(ID));
        assert_eq!(pick_client_id(None, None), None);
    }

    #[test]
    fn a_new_sign_in_ends_the_waiting_one() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap().to_string();
        let waiting = std::thread::spawn(move || wait_for_code(&server, "S", None).unwrap_err().to_string());
        end_earlier_sign_in(&addr);
        assert_eq!(waiting.join().unwrap(), SIGN_IN_RESTARTED);
    }

    #[test]
    fn authorize_url_has_fixed_params() {
        let u = authorize_url(AUTHORIZE_URL, ID, REDIRECT_URI, SCOPES, "C", "S");
        for p in [
            "https://accounts.spotify.com/authorize?client_id=0123456789abcdef0123456789ABCDEF",
            "code_challenge_method=S256",
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A8989%2Flogin",
            "state=S",
            "code_challenge=C",
            "user-library-modify",
        ] {
            assert!(u.contains(p), "{p}");
        }
    }

    #[test]
    fn busy_port_gives_clear_error() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        let err = bind_login_server(&format!("127.0.0.1:{port}")).err().expect("bind must fail").to_string();
        assert_eq!(err, format!("Port {port} is in use; close the other app and try again"));
    }

    #[test]
    fn a_waiting_sign_in_gives_up_its_port() {
        let old = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = old.server_addr().to_ip().unwrap().to_string();
        let waiting = std::thread::spawn(move || wait_for_code(&old, "S", None).unwrap_err().to_string());
        let new = take_port(&addr).expect("port handed over");
        assert_eq!(new.server_addr().to_ip().unwrap().to_string(), addr);
        assert_eq!(waiting.join().unwrap(), SIGN_IN_RESTARTED);
    }

    fn fake_spotify(refuse: &'static str) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        std::thread::spawn(move || {
            for mut req in server.incoming_requests() {
                let url = req.url().to_string();
                if url.starts_with("/authorize") {
                    let get = |key| query_param(&url, key).unwrap();
                    let answer = if get("client_id") == refuse { "error=access_denied".to_owned() } else { format!("code=code-{}", get("client_id")) };
                    let to = format!("{}?{answer}&state={}", get("redirect_uri"), get("state"));
                    let location = tiny_http::Header::from_bytes("Location", to).unwrap();
                    let _ = req.respond(tiny_http::Response::empty(302).with_header(location));
                } else {
                    let mut form = String::new();
                    req.as_reader().read_to_string(&mut form).unwrap();
                    let code = query_param(&format!("?{form}"), "code").unwrap();
                    assert!(query_param(&format!("?{form}"), "code_verifier").is_some());
                    let body = format!(r#"{{"access_token":"at-{code}","refresh_token":"rt-{code}","expires_in":3600}}"#);
                    let _ = req.respond(tiny_http::Response::from_string(body));
                }
            }
        });
        base
    }

    fn chain(refuse: &'static str) -> (Result<Tokens>, Result<Tokens>, String) {
        let base = fake_spotify(refuse);
        let (authorize, token) = (format!("{base}/authorize"), format!("{base}/token"));
        let provider = Provider { authorize: &authorize, token: &token };
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        runtime.block_on(async {
            let library = Leg::bind(&provider, "127.0.0.1:0", "library", "a b").unwrap();
            let jam = Leg::bind(&provider, "127.0.0.1:0", "jam", "c").unwrap();
            let http = reqwest::Client::new();
            let (start, next) = (library.url().to_owned(), Some(jam.url().to_owned()));
            let browser = http.clone();
            let tab = tokio::spawn(async move { browser.get(start).send().await.unwrap().text().await.unwrap() });
            let first = library.finish(&http, next).await;
            let second = jam.finish(&http, None).await;
            (first, second, tab.await.unwrap())
        })
    }

    #[test]
    fn one_tab_signs_in_both() {
        let (library, jam, page) = chain("nobody");
        assert_eq!(library.unwrap().refresh, "rt-code-library");
        assert_eq!(jam.unwrap().access, "at-code-jam");
        assert!(page.contains("Signed in. You can close this tab."), "{page}");
    }

    #[test]
    fn declining_the_second_part_keeps_the_first() {
        let (library, jam, _) = chain("jam");
        assert_eq!(library.unwrap().refresh, "rt-code-library");
        assert!(jam.unwrap_err().to_string().contains("access_denied"));
    }

    #[test]
    fn query_param_decodes() {
        assert_eq!(query_param("/login?code=a%2Bb&state=x", "code").as_deref(), Some("a+b"));
        assert_eq!(query_param("/login?state=x", "code"), None);
    }

    #[test]
    fn freshness_keeps_a_minute_margin() {
        let t = Tokens { access: String::new(), refresh: String::new(), expires_at: 1000 };
        assert!(t.fresh(939));
        assert!(!t.fresh(940));
    }
}
