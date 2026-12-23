use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

const LATEST: &str = "https://api.github.com/repos/fozenistaken/rustify/releases/latest";
const DOWNLOADS: &str = "https://github.com/fozenistaken/rustify/releases/download/";
pub const DOWNLOAD_PAGE: &str = "https://github.com/fozenistaken/rustify/releases/latest";
pub const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const INSTALLER: &str = "Rustify-Setup.exe";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Installer {
    url: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub version: String,
    pub installer: Option<Installer>,
}

fn parts(version: &str) -> Option<[u32; 3]> {
    let mut numbers = version.trim_start_matches('v').split('.').map(|n| n.parse().ok());
    let version = [numbers.next()??, numbers.next()??, numbers.next()??];
    numbers.next().is_none().then_some(version)
}

fn newer(tag: &str, current: &str) -> Option<String> {
    (parts(tag)? > parts(current)?).then(|| tag.trim_start_matches('v').to_owned())
}

fn found(release: Release, current: &str, installed: bool) -> Option<Found> {
    let version = newer(&release.tag_name, current)?;
    let installer = release.assets.into_iter().find(|a| installed && a.name == INSTALLER && a.browser_download_url.starts_with(DOWNLOADS));
    let installer = installer.and_then(|a| Some(Installer { sha256: a.digest?.strip_prefix("sha256:")?.to_lowercase(), url: a.browser_download_url }));
    Some(Found { version, installer })
}

fn was_installed() -> bool {
    cfg!(target_os = "windows") && std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").is_file())
}

pub async fn check(http: &reqwest::Client) -> Option<Found> {
    let release: Release = http.get(LATEST).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
    found(release, env!("CARGO_PKG_VERSION"), was_installed())
}

fn folder() -> PathBuf {
    std::env::temp_dir().join("rustify-update")
}

pub fn remove_old_download() {
    let _ = std::fs::remove_dir_all(folder());
}

fn verify(file: &Path, sha256: &str) -> Result<()> {
    let got: String = Sha256::digest(std::fs::read(file)?).iter().map(|b| format!("{b:02x}")).collect();
    if got != sha256 {
        bail!("The download does not match the release");
    }
    Ok(())
}

pub async fn install(http: &reqwest::Client, installer: &Installer, mut progress: impl FnMut(f32)) -> Result<()> {
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(INSTALLER);
    crate::setup::download(http, &installer.url, &file, &mut progress).await.map_err(|e| anyhow!("Download failed: {e}"))?;
    verify(&file, &installer.sha256)?;
    std::process::Command::new(&file).args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).spawn().context("The installer did not start")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_an_update() {
        assert_eq!(newer("v0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        for tag in ["v0.1.0", "v0.0.9", "nightly", "v0.2", "v0.2.0-beta", "v0.2.0.1"] {
            assert_eq!(newer(tag, "0.1.0"), None, "{tag}");
        }
    }

    fn release(tag: &str, url: &str, digest: Option<&str>) -> Release {
        let asset = Asset { name: INSTALLER.into(), browser_download_url: url.into(), digest: digest.map(str::to_owned) };
        Release { tag_name: tag.into(), assets: vec![asset] }
    }

    #[test]
    fn only_an_installed_copy_updates_itself_and_only_from_our_releases() {
        let ours = format!("{DOWNLOADS}v0.2.0/{INSTALLER}");
        let installer = |r, installed| found(r, "0.1.0", installed).unwrap().installer;
        assert_eq!(installer(release("v0.2.0", &ours, Some("sha256:AB")), true), Some(Installer { url: ours.clone(), sha256: "ab".into() }));
        assert_eq!(installer(release("v0.2.0", &ours, Some("sha256:AB")), false), None);
        assert_eq!(installer(release("v0.2.0", &ours, None), true), None);
        assert_eq!(installer(release("v0.2.0", "https://example.com/Rustify-Setup.exe", Some("sha256:AB")), true), None);
        assert_eq!(found(release("v0.1.0", &ours, Some("sha256:AB")), "0.1.0", true), None);
    }

    #[test]
    fn a_changed_download_is_refused() {
        let file = std::env::temp_dir().join(format!("rustify-verify-{}", std::process::id()));
        std::fs::write(&file, "abc").unwrap();
        assert!(verify(&file, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").is_ok());
        assert!(verify(&file, "00").is_err());
        std::fs::remove_file(file).unwrap();
    }
}
