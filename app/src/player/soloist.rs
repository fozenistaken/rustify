use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command as Process};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};

use super::{Command, Event, Health};

pub(crate) const DEVICE_NAME: &str = "Rustify";
pub(crate) const EXIT_EXPIRED: i32 = 10;
#[cfg(target_os = "windows")]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(target_os = "windows")]
pub(crate) const EXE_NAMES: [&str; 2] = ["Claude-soloist.exe", "soloist.exe"];
#[cfg(target_os = "macos")]
pub(crate) const EXE_NAMES: [&str; 2] = ["Claude-soloist", "soloist"];
const PAIRED_WAIT: Duration = Duration::from_secs(10);
const NO_KEY_MARKER: &str = "API key setup is incomplete";

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub enum Control {
    Send(Command),
    Restart,
    SignIn,
    Shutdown,
}

pub enum Update {
    Event(Event),
    Health(Health),
    PairingEnded,
}

enum Ended {
    SocketClosed,
    Restart,
    Shutdown,
}

pub(crate) fn data_dir() -> PathBuf {
    let soloist = crate::system::data_root().unwrap_or_default().join("soloist");
    if cfg!(target_os = "windows") { soloist.join("data") } else { soloist }
}

pub(crate) fn install_dir() -> Option<PathBuf> {
    crate::system::app_dir().map(|d| d.join("soloist"))
}

pub(crate) fn find_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let near_app = exe.ancestors().skip(1).map(|d| d.join("soloist"));
    install_dir().into_iter().chain(near_app).flat_map(|d| EXE_NAMES.map(|n| d.join(n))).find(|p| p.is_file())
}

async fn read_port() -> Option<u16> {
    tokio::fs::read_to_string(data_dir().join("ws.port")).await.ok()?.trim().parse().ok()
}

async fn connect(port: u16) -> Option<Socket> {
    tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}")).await.ok().map(|(ws, _)| ws)
}

fn watch_output(stream: impl tokio::io::AsyncRead + Unpin + Send + 'static, no_key: Arc<AtomicBool>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.contains(NO_KEY_MARKER) {
                no_key.store(true, Ordering::Relaxed);
            }
        }
    });
}

#[cfg(target_os = "macos")]
fn watchdog(owner: u32, child: u32) -> std::io::Result<std::process::Child> {
    const SCRIPT: &str = "while kill -0 $1 && kill -0 $2; do sleep 1; done; kill -0 $1 || kill $2";
    std::process::Command::new("/bin/sh")
        .args(["-c", SCRIPT, "sh", &owner.to_string(), &child.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

#[cfg(target_os = "macos")]
fn bind_to_app(child: &Child) {
    if let Some(Ok(mut watch)) = child.id().map(|pid| watchdog(std::process::id(), pid)) {
        std::thread::spawn(move || watch.wait());
    }
}

#[cfg(target_os = "windows")]
fn bind_to_app(child: &Child) {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    static JOB: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size);
        job as usize
    });
    if job != 0
        && let Some(process) = child.raw_handle()
    {
        unsafe { AssignProcessToJobObject(job as HANDLE, process as HANDLE) };
    }
}

async fn spawn() -> Result<(Child, Socket), Health> {
    let exe = find_exe().ok_or(Health::NotInstalled)?;
    let _ = tokio::fs::remove_file(data_dir().join("ws.port")).await;
    let cache = crate::store::Prefs::load().cache().to_string();
    let mut command = Process::new(&exe);
    #[cfg(target_os = "windows")]
    command.creation_flags(CREATE_NO_WINDOW);
    command.args(["-n", DEVICE_NAME, "-w", "127.0.0.1:0", "-z", &cache]).arg("-D").arg(data_dir());
    if let Some(root) = crate::system::test_root() {
        command.arg("-C").arg(root.join("soloist").join("cache"));
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| Health::Stopped(format!("Could not start Soloist: {e}")))?;
    bind_to_app(&child);
    let no_key = Arc::new(AtomicBool::new(false));
    if let Some(out) = child.stdout.take() {
        watch_output(out, no_key.clone());
    }
    if let Some(err) = child.stderr.take() {
        watch_output(err, no_key.clone());
    }
    for _ in 0..150 {
        if let Ok(Some(status)) = child.try_wait() {
            tokio::time::sleep(Duration::from_millis(100)).await;
            return Err(match status.code() {
                Some(EXIT_EXPIRED) => Health::Expired,
                _ if no_key.load(Ordering::Relaxed) => Health::NoKey,
                code => Health::Stopped(format!("Soloist exited ({})", code.map_or("no code".into(), |c| c.to_string()))),
            });
        }
        if let Some(port) = read_port().await
            && let Some(ws) = connect(port).await
        {
            return Ok((child, ws));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(Health::Stopped("Soloist did not open its control port".into()))
}

fn sign_player_in(http: &reqwest::Client, pid: Option<u32>, out: &async_channel::Sender<Update>) {
    let (http, out) = (http.clone(), out.clone());
    tokio::spawn(async move {
        if let (Some(pid), Some(account)) = (pid, crate::jam::auth::saved())
            && super::pair::pair(&http, pid, &account).await.is_ok()
        {
            tokio::time::sleep(PAIRED_WAIT).await;
        }
        let _ = out.send(Update::PairingEnded).await;
    });
}

async fn session(
    ws: Socket,
    pid: Option<u32>,
    http: &reqwest::Client,
    ctl: &async_channel::Receiver<Control>,
    out: &async_channel::Sender<Update>,
) -> Ended {
    let mut logged_in = None;
    let (mut tx, mut rx) = ws.split();
    if tx.send(Message::text(Command::GetQueue { limit: Some(10) }.to_json())).await.is_err() {
        return Ended::SocketClosed;
    }
    loop {
        tokio::select! {
            msg = rx.next() => match msg {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(ev) = serde_json::from_str::<Event>(&text) {
                        if let Event::AuthState { logged_in: now, .. } = &ev {
                            if !now && logged_in.is_none() && !crate::web_api::offline() {
                                sign_player_in(http, pid, out);
                            }
                            logged_in = Some(*now);
                        }
                        let _ = out.send(Update::Event(ev)).await;
                    }
                }
                Some(Ok(_)) => {}
                _ => return Ended::SocketClosed,
            },
            c = ctl.recv() => match c {
                Ok(Control::Send(cmd)) => {
                    if tx.send(Message::text(cmd.to_json())).await.is_err() {
                        return Ended::SocketClosed;
                    }
                }
                Ok(Control::SignIn) => {
                    if logged_in == Some(false) {
                        sign_player_in(http, pid, out);
                    }
                }
                Ok(Control::Restart) => return Ended::Restart,
                Ok(Control::Shutdown) | Err(_) => return Ended::Shutdown,
            },
        }
    }
}

async fn wait_for_restart(ctl: &async_channel::Receiver<Control>) -> bool {
    loop {
        match ctl.recv().await {
            Ok(Control::Restart) => return true,
            Ok(Control::Send(_) | Control::SignIn) => {}
            Ok(Control::Shutdown) | Err(_) => return false,
        }
    }
}

async fn stop(child: &mut Option<Child>) {
    if let Some(mut c) = child.take() {
        let _ = c.kill().await;
    }
}

pub async fn run(http: reqwest::Client, ctl: async_channel::Receiver<Control>, out: async_channel::Sender<Update>) {
    crate::setup::remove_old_players();
    let mut child: Option<Child> = None;
    let mut backoff = Duration::from_secs(1);
    loop {
        let _ = out.send(Update::Health(Health::Starting)).await;
        let running = child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        let existing = match read_port().await {
            Some(port) if running || child.is_none() => connect(port).await,
            _ => None,
        };
        let ws = match existing {
            Some(ws) => ws,
            None => {
                stop(&mut child).await;
                match spawn().await {
                    Ok((c, ws)) => {
                        child = Some(c);
                        ws
                    }
                    Err(h) => {
                        let fatal = matches!(h, Health::NotInstalled | Health::Expired | Health::NoKey);
                        let _ = out.send(Update::Health(h)).await;
                        if fatal {
                            if !wait_for_restart(&ctl).await {
                                return;
                            }
                        } else {
                            tokio::select! {
                                _ = tokio::time::sleep(backoff) => {}
                                r = wait_for_restart(&ctl) => if !r { return },
                            }
                            backoff = (backoff * 2).min(Duration::from_secs(10));
                        }
                        continue;
                    }
                }
            }
        };
        backoff = Duration::from_secs(1);
        crate::effects::player_started(child.as_ref().and_then(Child::id));
        let _ = out.send(Update::Health(Health::Running)).await;
        match session(ws, child.as_ref().and_then(Child::id), &http, &ctl, &out).await {
            Ended::Shutdown => {
                stop(&mut child).await;
                return;
            }
            Ended::Restart => {
                stop(&mut child).await;
                crate::setup::remove_old_players();
            }
            Ended::SocketClosed => {
                let _ = out.send(Update::Health(Health::Stopped("Player stopped".into()))).await;
                tokio::time::sleep(backoff).await;
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn the_player_ends_when_its_owner_dies() {
        let sleeper = || std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let (mut owner, mut player) = (sleeper(), sleeper());
        let mut watch = watchdog(owner.id(), player.id()).unwrap();
        owner.kill().unwrap();
        owner.wait().unwrap();
        assert!(!player.wait().unwrap().success());
        watch.wait().unwrap();
    }
}
