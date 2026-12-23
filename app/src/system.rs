#[cfg_attr(target_os = "macos", path = "system/macos.rs")]
#[cfg_attr(target_os = "windows", path = "system/windows.rs")]
mod os;

pub use os::{listening_ports, set, toast};

use std::path::{Path, PathBuf};

const APP_DIR: &str = "RustifyDesktop";
const OLD_APP_DIR: &str = "Rustify";
const OWN_PREFS_KEY: &str = "\"lib_grid\"";
pub const PREFS_FILE: &str = "prefs.json";

pub fn test_root() -> Option<PathBuf> {
    std::env::var_os("RUSTIFY_DATA_ROOT").filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn data_root() -> Option<PathBuf> {
    test_root().or_else(os::data_root)
}

pub fn app_dir() -> Option<PathBuf> {
    data_root().map(|root| root.join(APP_DIR))
}

fn move_old_data(root: &Path) {
    let (old, new) = (root.join(OLD_APP_DIR), root.join(APP_DIR));
    let ours = std::fs::read_to_string(old.join(PREFS_FILE)).is_ok_and(|text| text.contains(OWN_PREFS_KEY));
    if new.exists() || !ours || std::fs::create_dir_all(&new).is_err() {
        return;
    }
    for name in ["cache", "soloist", PREFS_FILE] {
        let _ = std::fs::rename(old.join(name), new.join(name));
    }
    let _ = std::fs::remove_dir(old);
}

pub fn adopt_old_data() {
    if let Some(root) = data_root() {
        move_old_data(&root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_old_data_moves() {
        let root = std::env::temp_dir().join(format!("rustify-test-move-{}", std::process::id()));
        let old = root.join(OLD_APP_DIR);
        std::fs::create_dir_all(old.join("cache")).unwrap();
        std::fs::write(old.join(PREFS_FILE), r#"{"theme":"theirs"}"#).unwrap();
        move_old_data(&root);
        assert!(old.join("cache").is_dir() && !root.join(APP_DIR).exists(), "another app's data stays");
        std::fs::write(old.join(PREFS_FILE), serde_json::to_vec_pretty(&crate::store::Prefs::default()).unwrap()).unwrap();
        move_old_data(&root);
        assert!(root.join(APP_DIR).join("cache").is_dir() && root.join(APP_DIR).join(PREFS_FILE).is_file());
        assert!(!old.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_the_ports_a_process_listens_on() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        assert!(super::listening_ports(std::process::id()).contains(&port));
        drop(held);
        assert!(!super::listening_ports(std::process::id()).contains(&port));
    }
}
