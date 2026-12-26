use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::nav::{Route, id_of};
use crate::player::soloist::{self, Control, Update};
use crate::player::Command;
use crate::{cache, jam, setup};
use crate::web_api::WebApi;
use crate::web_api::player::{Device, Remote};
use crate::web_api::library::{Home, Library, Me, PageData, PlaylistChanges, Profile, SearchResults, Track};

const REMOTE_POLL_SECS: u64 = 3;
const SONG_GAP: std::time::Duration = std::time::Duration::from_millis(300);
const IDLE_POLL_SECS: u64 = 30;
const BACKGROUND_POLL_SECS: u64 = 60;

#[derive(Clone)]
pub enum Request {
    Player(Command),
    RestartPlayer,
    Cover(String),
    SignIn,
    SignOut,
    CheckSaved(String),
    SetSaved(String, bool),
    LoadLibrary,
    LoadPage(Route),
    LoadHome,
    Search(String),
    NameSongs(Vec<String>),
    PlayIn { context: Option<String>, uris: Vec<String>, track: String, here: bool },
    Remote(Command),
    LoadDevices,
    Transfer(String),
    AddToPlaylist { playlist: String, name: String, uris: Vec<String> },
    RemoveFromPlaylist { playlist: String, uris: Vec<String> },
    Members(Vec<(String, String)>),
    CreatePlaylist { name: String, uris: Vec<String> },
    UpdatePlaylist(String, PlaylistChanges),
    DeletePlaylist(String),
    Shutdown,
    Focus(bool),
    Jam(jam::worker::Action),
    LoadProfile,
    InstallPlayer,
    OpenUpdate,
    InstallUpdate(crate::update::Installer),
    SaveKey(String),
    ClientIdChanged,
}

pub enum Msg {
    Player(Update),
    Cover(String, Vec<u8>),
    Auth { signed_in: bool, error: Option<String> },
    Saved(String, bool),
    Me(Me),
    Library(Library),
    Page(Route, PageData),
    PageFailed(Route, String),
    Home(Home),
    HomeFailed(String),
    Search(String, SearchResults),
    Song(String, Track),
    Notice(String),
    Created { uri: String, name: String, added: Vec<String> },
    DeleteFailed(String),
    Devices(Vec<Device>),
    DevicesFailed(String),
    Remote(Option<Remote>),
    Jam(Option<jam::api::Jam>),
    JamFailed(String),
    JamSignIn,
    JamOffer(String, Option<String>),
    Radio(String, Option<String>),
    Members(String, Vec<String>),
    Profile(Profile),
    ProfileFailed(String),
    InstallProgress(f32),
    Update(crate::update::Found),
    UpdateProgress(f32),
    UpdateStarted(Result<(), String>),
    PlayerInstalled(Result<(), String>),
    KeySaved(Result<(), String>),
}

pub struct Backend {
    pub requests: async_channel::Sender<Request>,
    pub messages: async_channel::Receiver<Msg>,
    pub stopped: async_channel::Receiver<()>,
}

pub fn start() -> Backend {
    let (req_tx, req_rx) = async_channel::unbounded();
    let (msg_tx, msg_rx) = async_channel::unbounded();
    let (stop_tx, stop_rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("backend".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(serve(req_rx, msg_tx));
            let _ = stop_tx.send_blocking(());
        })
        .expect("backend thread");
    Backend { requests: req_tx, messages: msg_rx, stopped: stop_rx }
}

async fn serve(requests: async_channel::Receiver<Request>, out: async_channel::Sender<Msg>) {
    let http = reqwest::Client::builder().user_agent("Rustify").build().expect("http client");
    let (ctl_tx, ctl_rx) = async_channel::unbounded();
    let (upd_tx, upd_rx) = async_channel::unbounded();
    let player = tokio::spawn(soloist::run(http.clone(), ctl_rx, upd_tx));
    let fwd = out.clone();
    tokio::spawn(async move {
        while let Ok(u) = upd_rx.recv().await {
            let _ = fwd.send(Msg::Player(u)).await;
        }
    });

    if !crate::web_api::offline() {
        let (http, out) = (http.clone(), out.clone());
        tokio::spawn(async move {
            crate::update::remove_old_download();
            loop {
                if let Some(found) = crate::update::check(&http).await {
                    let _ = out.send(Msg::Update(found)).await;
                }
                tokio::time::sleep(crate::update::EVERY).await;
            }
        });
    }

    let api = WebApi::new(http.clone());
    let _ = out.send(Msg::Auth { signed_in: !api.signed_out().await, error: None }).await;
    let (focus_tx, focus_rx) = tokio::sync::watch::channel(true);
    tokio::spawn(poll_remote(api.clone(), out.clone(), focus_rx));
    let (jam_tx, jam_rx) = async_channel::unbounded();
    tokio::spawn(jam::worker::run(jam_rx, out.clone(), ctl_tx.clone()));

    while let Ok(req) = requests.recv().await {
        match req {
            Request::Player(cmd) => {
                let _ = ctl_tx.send(Control::Send(cmd)).await;
            }
            Request::RestartPlayer => {
                let _ = ctl_tx.send(Control::Restart).await;
            }
            Request::Cover(url) => {
                let http = http.clone();
                let out = out.clone();
                tokio::spawn(async move {
                    if let Ok(res) = http.get(&url).send().await
                        && res.status().is_success()
                        && let Ok(bytes) = res.bytes().await
                    {
                        let _ = out.send(Msg::Cover(url, bytes.to_vec())).await;
                    }
                });
            }
            Request::Shutdown => break,
            Request::Focus(active) => {
                let _ = focus_tx.send(active);
            }
            Request::PlayIn { context, uris, track, here } => {
                let (api, out, ctl) = (api.clone(), out.clone(), ctl_tx.clone());
                tokio::spawn(async move {
                    if api.play_in(context.as_deref(), &uris, &track, here).await.is_err() {
                        let uri = if track.is_empty() { context } else { Some(track) };
                        let _ = ctl.send(Control::Send(Command::Play { uri })).await;
                        let _ = out.send(Msg::Notice("Played the song alone: Spotify did not accept the list.".into())).await;
                    }
                });
            }
            Request::OpenUpdate => {
                let _ = crate::web_api::auth::open_browser(crate::update::DOWNLOAD_PAGE);
            }
            Request::InstallUpdate(installer) => {
                let (http, out) = (http.clone(), out.clone());
                tokio::spawn(async move {
                    let progress = |p| {
                        let _ = out.try_send(Msg::UpdateProgress(p));
                    };
                    let res = crate::update::install(&http, &installer, progress).await.map_err(|e| e.to_string());
                    let _ = out.send(Msg::UpdateStarted(res)).await;
                });
            }
            Request::InstallPlayer => {
                let (http, out, ctl) = (http.clone(), out.clone(), ctl_tx.clone());
                tokio::spawn(async move {
                    let progress = |p| {
                        let _ = out.try_send(Msg::InstallProgress(p));
                    };
                    let res = setup::install_player(&http, progress).await.map_err(|e| e.to_string());
                    if res.is_ok() {
                        let _ = ctl.send(Control::Restart).await;
                    }
                    let _ = out.send(Msg::PlayerInstalled(res)).await;
                });
            }
            Request::SaveKey(key) => {
                let (out, ctl) = (out.clone(), ctl_tx.clone());
                tokio::spawn(async move {
                    let res = setup::save_key(&key).await.map_err(|e| e.to_string());
                    if res.is_ok() {
                        let _ = ctl.send(Control::Restart).await;
                    }
                    let _ = out.send(Msg::KeySaved(res)).await;
                });
            }
            Request::Jam(action) => {
                let _ = jam_tx.send(action).await;
            }
            Request::SignIn => {
                let (api, http, out, ctl) = (api.clone(), http.clone(), out.clone(), ctl_tx.clone());
                tokio::spawn(async move {
                    if sign_in(&api, &http, &out).await {
                        let _ = ctl.send(Control::SignIn).await;
                    }
                });
            }
            web_req => {
                if matches!(web_req, Request::SignOut) {
                    let _ = jam_tx.send(jam::worker::Action::Forget).await;
                }
                tokio::spawn(web(api.clone(), web_req, out.clone()));
            }
        }
    }
    let _ = ctl_tx.send(Control::Shutdown).await;
    let _ = player.await;
}

async fn web(api: WebApi, req: Request, out: async_channel::Sender<Msg>) {
    let was_signed_in = !api.signed_out().await;
    match req {
        Request::Remote(cmd) => {
            if let Err(e) = api.remote_command(&cmd).await {
                let _ = out.send(Msg::Notice(format!("The other device did not respond: {e}"))).await;
            }
        }
        Request::LoadDevices => {
            let msg = match api.devices().await {
                Ok(d) => Msg::Devices(d),
                Err(e) => Msg::DevicesFailed(e.to_string()),
            };
            let _ = out.send(msg).await;
        }
        Request::Transfer(id) => {
            if let Err(e) = api.transfer(&id).await {
                let _ = out.send(Msg::Notice(format!("Could not move playback: {e}"))).await;
            }
            if let Ok(r) = api.remote_state().await {
                let _ = out.send(Msg::Remote(r)).await;
            }
        }
        Request::SignOut => {
            api.sign_out().await;
            crate::jam::auth::forget();
            cache::clear();
            let _ = out.send(Msg::Auth { signed_in: false, error: None }).await;
            return;
        }
        Request::ClientIdChanged => {
            api.sign_out().await;
            cache::clear();
            let _ = out.send(Msg::Auth { signed_in: false, error: None }).await;
            return;
        }
        Request::CheckSaved(uri) => {
            if let Ok(saved) = api.is_saved(&uri).await {
                let _ = out.send(Msg::Saved(uri, saved)).await;
            }
        }
        Request::SetSaved(uri, saved) => {
            let ok = api.set_saved(&uri, saved).await.is_ok();
            cache::forget(cache::LIBRARY);
            if let Some(key) = cache::page_key(&Route::Liked) {
                cache::forget(&key);
            }
            let _ = out.send(Msg::Saved(uri, if ok { saved } else { !saved })).await;
        }
        Request::LoadLibrary => {
            if !was_signed_in {
                return;
            }
            let me = cache::load::<Me>(cache::ME, cache::ME_AGE);
            if let Some(c) = &me {
                let _ = out.send(Msg::Me(c.data.clone())).await;
            }
            if !me.is_some_and(|c| c.fresh)
                && let Ok(me) = api.me().await
            {
                cache::save(cache::ME, &me);
                let _ = out.send(Msg::Me(me)).await;
            }
            let library = cache::load::<Library>(cache::LIBRARY, cache::LIBRARY_AGE);
            if let Some(c) = &library {
                let _ = out.send(Msg::Library(c.data.clone())).await;
            }
            if !library.is_some_and(|c| c.fresh && c.data.playlists.iter().all(|p| p.snapshot.is_some())) {
                reload_library(&api, &out).await;
            }
        }
        Request::LoadHome => {
            if !was_signed_in {
                return;
            }
            cached_then_fresh(&out, cache::HOME, cache::HOME_AGE, api.home(), Msg::Home, Msg::HomeFailed).await;
        }
        Request::LoadProfile => {
            if !was_signed_in {
                return;
            }
            cached_then_fresh(&out, cache::PROFILE, cache::PROFILE_AGE, api.profile(), Msg::Profile, Msg::ProfileFailed).await;
        }
        Request::Search(q) => {
            if let Ok(r) = api.search(&q).await {
                let _ = out.send(Msg::Search(q, r)).await;
            }
        }
        Request::NameSongs(uris) => {
            for uri in uris {
                let Some(id) = uri.strip_prefix("spotify:track:") else { continue };
                let key = cache::song_key(id);
                let known = cache::load::<Track>(&key, cache::SONG_AGE).filter(|c| c.fresh).map(|c| c.data);
                let song = match known {
                    Some(song) => song,
                    None => {
                        let Ok(song) = api.track(id).await else { continue };
                        cache::save(&key, &song);
                        tokio::time::sleep(SONG_GAP).await;
                        song
                    }
                };
                let _ = out.send(Msg::Song(uri, song)).await;
            }
        }
        Request::LoadPage(route) => {
            let key = cache::page_key(&route);
            let cached = key.as_deref().and_then(|k| cache::load::<PageData>(k, cache::PAGE_AGE));
            if let Some(c) = &cached {
                let _ = out.send(Msg::Page(route.clone(), c.data.clone())).await;
                if c.fresh && c.data.complete {
                    return;
                }
            }
            let mut last = None;
            let shown = cached.is_some();
            let sink = |p: PageData| {
                last = Some(p.clone());
                if !shown || p.complete {
                    let _ = out.try_send(Msg::Page(route.clone(), p));
                }
            };
            let res = match &route {
                Route::Liked => api.liked(sink).await,
                Route::Playlist(id) => api.playlist(id, sink).await,
                Route::Album(id) => api.album(id, sink).await,
                Route::Show(id) => api.show(id, sink).await,
                Route::Artist(id) => api.artist(id).await.map(sink),
                Route::Home | Route::Search(_) | Route::Settings | Route::Profile | Route::Dj => Ok(()),
            };
            match res {
                Ok(()) => {
                    if let (Some(k), Some(p)) = (&key, &last)
                        && p.complete
                    {
                        cache::save(k, p);
                    }
                }
                Err(_) if cached.is_some() => {}
                Err(e) => {
                    let _ = out.send(Msg::PageFailed(route, e.to_string())).await;
                }
            }
        }
        Request::Members(playlists) => {
            for (playlist, snapshot) in playlists {
                let key = cache::members_key(id_of(&playlist));
                let uris = match cache::load::<(String, Vec<String>)>(&key, std::time::Duration::MAX) {
                    Some(c) if c.data.0 == snapshot => c.data.1,
                    _ => match api.playlist_uris(id_of(&playlist)).await {
                        Ok(uris) => {
                            cache::save(&key, &(snapshot, uris.clone()));
                            uris
                        }
                        Err(_) => continue,
                    },
                };
                if out.send(Msg::Members(playlist, uris)).await.is_err() {
                    break;
                }
            }
        }
        Request::AddToPlaylist { playlist, name, uris } => {
            if let Some(key) = cache::page_key(&Route::Playlist(id_of(&playlist).to_owned())) {
                cache::forget(&key);
            }
            cache::forget(&cache::members_key(id_of(&playlist)));
            let text = match api.add_to_playlist(id_of(&playlist), &uris).await {
                Ok(()) => format!("Added to {name}"),
                Err(e) => format!("Could not add to {name}: {e}"),
            };
            let _ = out.send(Msg::Notice(text)).await;
        }
        Request::CreatePlaylist { name, uris } => match api.create_playlist(&name).await {
            Ok(uri) => {
                let added = if uris.is_empty() || api.add_to_playlist(id_of(&uri), &uris).await.is_ok() { uris } else { Vec::new() };
                let _ = out.send(Msg::Created { uri, name, added }).await;
                reload_library(&api, &out).await;
            }
            Err(e) => {
                let _ = out.send(Msg::Notice(format!("Could not create the playlist: {e}"))).await;
            }
        },
        Request::UpdatePlaylist(uri, changes) => {
            if let Some(key) = cache::page_key(&Route::Playlist(id_of(&uri).to_owned())) {
                cache::forget(&key);
            }
            if let Err(e) = api.update_playlist(id_of(&uri), &changes).await {
                let _ = out.send(Msg::Notice(format!("Could not save the changes: {e}"))).await;
            }
            reload_library(&api, &out).await;
            let route = Route::Playlist(id_of(&uri).to_owned());
            let sink = |p: PageData| {
                let _ = out.try_send(Msg::Page(route.clone(), p));
            };
            let _ = api.playlist(id_of(&uri), sink).await;
        }
        Request::DeletePlaylist(uri) => {
            if let Err(e) = api.set_saved(&uri, false).await {
                let _ = out.send(Msg::DeleteFailed(uri)).await;
                let _ = out.send(Msg::Notice(format!("Could not delete the playlist: {e}"))).await;
            }
            reload_library(&api, &out).await;
        }
        Request::RemoveFromPlaylist { playlist, uris } => {
            if let Some(key) = cache::page_key(&Route::Playlist(id_of(&playlist).to_owned())) {
                cache::forget(&key);
            }
            cache::forget(&cache::members_key(id_of(&playlist)));
            if let Err(e) = api.remove_from_playlist(id_of(&playlist), &uris).await {
                let _ = out.send(Msg::Notice(format!("Could not remove the song: {e}"))).await;
                let route = Route::Playlist(id_of(&playlist).to_owned());
                let sink = |p: PageData| {
                    let _ = out.try_send(Msg::Page(route.clone(), p));
                };
                let _ = api.playlist(id_of(&playlist), sink).await;
            }
        }
        _ => {}
    }
    if was_signed_in && api.signed_out().await {
        let _ = out.send(Msg::Auth { signed_in: false, error: None }).await;
    }
}

async fn cached_then_fresh<T: Serialize + DeserializeOwned>(
    out: &async_channel::Sender<Msg>,
    key: &str,
    max_age: std::time::Duration,
    fetch: impl Future<Output = anyhow::Result<T>>,
    loaded: fn(T) -> Msg,
    failed: fn(String) -> Msg,
) {
    let cached = cache::load::<T>(key, max_age);
    let (shown, fresh) = (cached.is_some(), cached.as_ref().is_some_and(|c| c.fresh));
    if let Some(c) = cached {
        let _ = out.send(loaded(c.data)).await;
    }
    if fresh {
        return;
    }
    match fetch.await {
        Ok(data) => {
            cache::save(key, &data);
            let _ = out.send(loaded(data)).await;
        }
        Err(e) if !shown => {
            let _ = out.send(failed(e.to_string())).await;
        }
        Err(_) => {}
    }
}

async fn sign_in(api: &WebApi, http: &reqwest::Client, out: &async_channel::Sender<Msg>) -> bool {
    let jam = (!jam::auth::has_credentials()).then(jam::auth::leg).and_then(Result::ok);
    let restarted = |e: &anyhow::Error| e.to_string() == crate::web_api::auth::SIGN_IN_RESTARTED;
    if api.signed_out().await {
        match api.sign_in(jam.as_ref().map(|j| j.url().to_owned())).await {
            Ok(()) => {
                let _ = out.send(Msg::Auth { signed_in: true, error: None }).await;
            }
            Err(e) if restarted(&e) => return false,
            Err(e) => {
                let _ = out.send(Msg::Auth { signed_in: false, error: Some(e.to_string()) }).await;
                return false;
            }
        }
    } else if let Some(leg) = &jam
        && crate::web_api::auth::open_browser(leg.url()).is_err()
    {
        return true;
    }
    if let Some(leg) = jam
        && let Err(e) = jam::auth::finish(http, leg).await
    {
        if restarted(&e) {
            return false;
        }
        let _ = out.send(Msg::Notice("Jam is not signed in yet. You can sign in from the Jam card.".into())).await;
    }
    true
}

async fn reload_library(api: &WebApi, out: &async_channel::Sender<Msg>) {
    let msg = match api.library().await {
        Ok(l) => {
            cache::save(cache::LIBRARY, &l);
            Msg::Library(l)
        }
        Err(e) => Msg::Notice(format!("Could not load your library: {e}")),
    };
    let _ = out.send(msg).await;
}

fn next_poll(remote: Option<&Remote>, focused: bool) -> Option<u64> {
    let playing = remote.filter(|r| r.status == crate::player::Status::Playing);
    match (playing, focused) {
        (Some(_), true) => Some(REMOTE_POLL_SECS),
        (Some(r), false) => {
            let duration = r.item.as_ref().and_then(|i| i.decorations.playback.as_ref()).map_or(0., |p| p.duration_ms);
            let left = ((duration - r.position.position_ms) / 1000.).max(0.) as u64 + 2;
            Some(left.clamp(REMOTE_POLL_SECS, BACKGROUND_POLL_SECS))
        }
        (None, true) => Some(IDLE_POLL_SECS),
        (None, false) => None,
    }
}

async fn poll_remote(api: WebApi, out: async_channel::Sender<Msg>, mut focus: tokio::sync::watch::Receiver<bool>) {
    loop {
        let mut remote = None;
        if !api.signed_out().await
            && let Ok(r) = api.remote_state().await
        {
            remote = r.clone();
            if out.send(Msg::Remote(r)).await.is_err() {
                break;
            }
        }
        let Some(secs) = next_poll(remote.as_ref(), *focus.borrow_and_update()) else {
            if focus.wait_for(|active| *active).await.is_err() {
                break;
            }
            continue;
        };
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(secs)) => {}
            changed = focus.changed() => if changed.is_err() { break },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{Decorations, Entity, EntityPlayback, Position, Status};

    fn playing(at_ms: f64, status: Status) -> Remote {
        let item = Entity {
            decorations: Decorations { playback: Some(EntityPlayback { duration_ms: 200_000. }), ..Default::default() },
            ..Default::default()
        };
        Remote {
            device: "Phone".into(),
            status,
            item: Some(item),
            context: None,
            position: Position { position_ms: at_ms, timestamp_ms: 0., speed: 1. },
            volume: None,
            options: Default::default(),
        }
    }

    #[test]
    fn polling_slows_when_nobody_watches() {
        let early = playing(10_000., Status::Playing);
        let near_end = playing(190_000., Status::Playing);
        let paused = playing(10_000., Status::Paused);
        assert_eq!(next_poll(Some(&early), true), Some(REMOTE_POLL_SECS));
        assert_eq!(next_poll(Some(&early), false), Some(BACKGROUND_POLL_SECS));
        assert_eq!(next_poll(Some(&near_end), false), Some(12));
        assert_eq!(next_poll(Some(&paused), true), Some(IDLE_POLL_SECS));
        assert_eq!(next_poll(Some(&paused), false), None);
        assert_eq!(next_poll(None, false), None);
    }
}
