use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use tokio::io::AsyncWriteExt as _;
use tokio::process::Command;

use crate::player::soloist;
use crate::store::Prefs;
use crate::web_api::auth;
use crate::{secrets, system};

pub const AI_PROMPT: &str = "Help me set up this app: follow AI_SETUP.md in its GitHub repository, one step at a time. \
Do not ask me for my player key or Client Secret.";
pub const DASHBOARD_URL: &str = "https://developer.spotify.com/dashboard";
pub const KEY_URL: &str = "https://developer.spotify.com/dashboard/soloist";
pub const PLAYER_PAGE: &str = "https://developer.spotify.com/documentation/soloist";
pub const PLAYER_TERMS: &str = "https://www.spotify.com/legal/end-user-agreement/";
#[cfg(target_os = "windows")]
const DOWNLOAD_URL: &str = "https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip";
#[cfg(target_os = "macos")]
const DOWNLOAD_URL: &str = "https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz";
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const KEY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    App,
    Player,
    Key,
    SignIn,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::App, Step::Player, Step::Key, Step::SignIn];
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Status {
    pub client_id: bool,
    pub player: bool,
    pub key: bool,
    pub signed_in: bool,
}

impl Status {
    pub fn done(self, step: Step) -> bool {
        match step {
            Step::App => self.client_id,
            Step::Player => self.player,
            Step::Key => self.key,
            Step::SignIn => self.signed_in,
        }
    }

    pub fn open_step(self) -> Option<Step> {
        Step::ALL.into_iter().find(|&s| !self.done(s))
    }

    pub fn json(self) -> String {
        let player = if self.player { "installed" } else { "missing" };
        format!(
            r#"{{"client_id":{},"player":"{player}","key":{},"signed_in":{}}}"#,
            self.client_id, self.key, self.signed_in
        )
    }
}

pub fn status() -> Status {
    let client_id = auth::client_id().is_some();
    Status {
        client_id,
        player: soloist::find_exe().is_some(),
        key: soloist::data_dir().join("credentials").join("api_key").is_file(),
        signed_in: client_id && secrets::load(auth::REFRESH_SECRET).is_some(),
    }
}

pub fn set_client_id(prefs: &mut Prefs, id: String) -> bool {
    let changed = prefs.client_id.as_deref() != Some(id.as_str());
    prefs.client_id = Some(id);
    prefs.save();
    changed
}

fn quiet(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(target_os = "windows")]
    command.creation_flags(soloist::CREATE_NO_WINDOW);
    command.stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    command
}

fn system_tar() -> PathBuf {
    #[cfg(target_os = "windows")]
    return PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("tar.exe");
    #[cfg(target_os = "macos")]
    return PathBuf::from("/usr/bin/tar");
}

fn holds_player(dir: &Path) -> bool {
    dir.join(soloist::EXE_NAMES[1]).is_file()
}

async fn unpack_into(archive: &Path, target: &Path) -> Result<()> {
    let stage = target.with_extension(format!("new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    let res = unpack_and_swap(archive, &stage, target).await;
    let _ = std::fs::remove_dir_all(&stage);
    res
}

async fn unpack_and_swap(archive: &Path, stage: &Path, target: &Path) -> Result<()> {
    let status = quiet(&system_tar()).arg("-xf").arg(archive).arg("-C").arg(stage).stdin(Stdio::null()).status().await?;
    if !status.success() {
        bail!("Could not unpack the download");
    }
    let inner = std::fs::read_dir(stage)?.filter_map(|e| Some(e.ok()?.path()));
    let root = std::iter::once(stage.to_owned())
        .chain(inner)
        .find(|d| holds_player(d))
        .context("The download did not contain the player")?;
    let old = target.with_extension(format!("old-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&old);
    let had_old = target.exists();
    if had_old {
        std::fs::rename(target, &old).context("Could not replace the old player; close it and try again")?;
    }
    if let Err(e) = std::fs::rename(&root, target) {
        if had_old {
            let _ = std::fs::rename(&old, target);
        }
        return Err(anyhow!("Could not install the player: {e}"));
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

fn remove_old_copies(target: &Path) {
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else { return };
    let prefix = format!("{}.old-", name.to_string_lossy());
    for entry in std::fs::read_dir(parent).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

pub fn remove_old_players() {
    if let Some(target) = soloist::install_dir() {
        remove_old_copies(&target);
    }
}

pub(crate) async fn download(http: &reqwest::Client, url: &str, to: &Path, progress: &mut impl FnMut(f32)) -> Result<()> {
    let mut res = http.get(url).timeout(DOWNLOAD_TIMEOUT).send().await?.error_for_status()?;
    let total = res.content_length().filter(|&n| n > 0);
    let mut file = tokio::fs::File::create(to).await?;
    let (mut got, mut shown) = (0u64, 0u64);
    while let Some(chunk) = res.chunk().await? {
        file.write_all(&chunk).await?;
        got += chunk.len() as u64;
        if let Some(percent) = total.map(|t| got * 100 / t)
            && percent != shown
        {
            shown = percent;
            progress(percent as f32 / 100.);
        }
    }
    file.flush().await?;
    Ok(())
}

pub async fn install_player(http: &reqwest::Client, mut progress: impl FnMut(f32)) -> Result<()> {
    let target = soloist::install_dir().context("No data folder")?;
    let temp = std::env::temp_dir().join(format!("rustify-player-{}", std::process::id()));
    std::fs::create_dir_all(&temp)?;
    let archive = temp.join(DOWNLOAD_URL.rsplit('/').next().unwrap_or_default());
    let res = match download(http, DOWNLOAD_URL, &archive, &mut progress).await {
        Ok(()) => unpack_into(&archive, &target).await,
        Err(e) => Err(anyhow!("Download failed: {e}")),
    };
    let _ = std::fs::remove_dir_all(&temp);
    res
}

async fn run_key_setup(exe: &Path, data_dir: &Path, key: &str) -> Result<()> {
    let mut child = quiet(exe).arg("setup-api-key").arg("--data-dir").arg(data_dir).stdin(Stdio::piped()).spawn()?;
    let mut stdin = child.stdin.take().context("No input to the player")?;
    let written = stdin.write_all(format!("{}\n", key.trim()).as_bytes()).await;
    drop(stdin);
    let status = tokio::time::timeout(KEY_TIMEOUT, child.wait()).await.context("The player did not answer")??;
    match status.code() {
        Some(0) => Ok(written?),
        Some(soloist::EXIT_EXPIRED) => bail!("The player has expired. Update it first."),
        _ => bail!("The player did not accept that key. Copy it again from the key page."),
    }
}

pub async fn save_key(key: &str) -> Result<()> {
    let exe = soloist::find_exe().context("Install the player first")?;
    run_key_setup(&exe, &soloist::data_dir(), key).await
}

#[cfg(target_os = "windows")]
fn use_parent_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

pub fn run_cli(args: &[String]) -> Option<i32> {
    let command = args.first()?.as_str();
    if !matches!(command, "--setup-status" | "--client-id" | "--install-player" | "--forget") {
        return None;
    }
    #[cfg(target_os = "windows")]
    use_parent_console();
    let result = match command {
        "--setup-status" => Ok(status().json()),
        "--client-id" => save_client_id(args.get(1).map(String::as_str)),
        "--forget" => {
            forget_sign_ins();
            Ok("Signed out".into())
        }
        _ => install_from_cli(),
    };
    Some(match result {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(e) => {
            println!("Error: {e}");
            1
        }
    })
}

fn save_client_id(text: Option<&str>) -> Result<String> {
    let id = text.and_then(auth::parse_client_id).context("A Client ID is 32 letters and digits (0-9, a-f)")?;
    if set_client_id(&mut Prefs::load(), id) {
        secrets::delete(auth::REFRESH_SECRET);
    }
    Ok("Client ID saved".into())
}

fn forget_sign_ins() {
    secrets::delete(auth::REFRESH_SECRET);
    crate::jam::auth::forget();
}

fn install_from_cli() -> Result<String> {
    system::data_root().context("No data folder")?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let http = reqwest::Client::builder().user_agent("Rustify").build()?;
    runtime.block_on(install_player(&http, |_| {}))?;
    Ok("Player installed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rustify-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn run<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
    }

    #[test]
    fn the_open_step_is_the_first_one_missing() {
        let mut s = Status::default();
        assert_eq!(s.open_step(), Some(Step::App));
        s.client_id = true;
        assert_eq!(s.open_step(), Some(Step::Player));
        s.player = true;
        assert_eq!(s.open_step(), Some(Step::Key));
        s.key = true;
        assert_eq!(s.open_step(), Some(Step::SignIn));
        s.signed_in = true;
        assert_eq!(s.open_step(), None);
        s.player = false;
        assert_eq!(s.open_step(), Some(Step::Player), "a returning user sees the missing step");
    }

    #[test]
    fn status_prints_as_json() {
        let s = Status { client_id: true, player: false, key: false, signed_in: true };
        assert_eq!(s.json(), r#"{"client_id":true,"player":"missing","key":false,"signed_in":true}"#);
        let v: serde_json::Value = serde_json::from_str(&Status { player: true, ..s }.json()).unwrap();
        assert_eq!(v["player"], "installed");
    }

    #[test]
    fn the_key_goes_to_the_player_on_stdin() {
        let dir = Scratch::new("key");
        #[cfg(target_os = "windows")]
        let (stub, script) = (
            dir.0.join("stub.cmd"),
            "@echo off\r\nset /p KEY=\r\nif \"%KEY%\"==\"\" exit /b 1\r\nif not \"%KEY: =%\"==\"%KEY%\" exit /b 1\r\nexit /b 0\r\n",
        );
        #[cfg(target_os = "macos")]
        let (stub, script) = (dir.0.join("stub.sh"), "#!/bin/sh\nread -r KEY\ncase \"$KEY\" in \"\"|*\" \"*) exit 1;; esac\n");
        std::fs::write(&stub, script).unwrap();
        #[cfg(target_os = "macos")]
        std::fs::set_permissions(&stub, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        run(async {
            run_key_setup(&stub, &dir.0, "  abc123  ").await.unwrap();
            for bad in ["ab c", ""] {
                let err = run_key_setup(&stub, &dir.0, bad).await.unwrap_err().to_string();
                assert!(err.starts_with("The player did not accept"), "{err}");
                assert!(bad.is_empty() || !err.contains(bad), "the key stays out of the message");
            }
        });
    }

    #[test]
    fn old_player_copies_are_removed() {
        let dir = Scratch::new("old");
        for name in ["soloist", "soloist.old-12", "other"] {
            std::fs::create_dir_all(dir.0.join(name)).unwrap();
        }
        remove_old_copies(&dir.0.join("soloist"));
        assert!(dir.0.join("soloist").is_dir() && dir.0.join("other").is_dir());
        assert!(!dir.0.join("soloist.old-12").exists());
    }

    #[test]
    fn a_failed_install_keeps_the_old_player() {
        let dir = Scratch::new("install");
        let target = dir.0.join("player");
        let installed = target.join(soloist::EXE_NAMES[1]);
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(&installed, "old").unwrap();
        let pack = |name: &str, file: &str| {
            std::fs::write(dir.0.join(file), "new").unwrap();
            let done = std::process::Command::new(system_tar()).current_dir(&dir.0).args(["-a", "-cf", name, file]).status().unwrap();
            assert!(done.success());
            dir.0.join(name)
        };
        run(async {
            let broken = dir.0.join("broken.zip");
            std::fs::write(&broken, "not an archive").unwrap();
            assert!(unpack_into(&broken, &target).await.is_err());
            assert!(unpack_into(&pack("empty.zip", "readme.txt"), &target).await.is_err());
            assert_eq!(std::fs::read_to_string(&installed).unwrap(), "old");
            unpack_into(&pack("good.zip", soloist::EXE_NAMES[1]), &target).await.unwrap();
            assert_eq!(std::fs::read_to_string(&installed).unwrap(), "new");
            let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().filter_map(|e| Some(e.ok()?.path())).filter(|p| p.is_dir()).collect();
            assert_eq!(left, std::slice::from_ref(&target));
        });
    }
}
