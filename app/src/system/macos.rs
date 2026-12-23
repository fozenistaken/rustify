use std::path::{Path, PathBuf};

const AGENT: &str = "com.rustify.desktop";

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn data_root() -> Option<PathBuf> {
    home().map(|h| h.join("Library").join("Application Support"))
}

fn agent_plist(exe: &Path) -> String {
    let exe = exe.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{AGENT}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
    )
}

pub fn set(on: bool) -> bool {
    let Some(dir) = home().map(|h| h.join("Library").join("LaunchAgents")) else { return false };
    let file = dir.join(format!("{AGENT}.plist"));
    if !on {
        return std::fs::remove_file(&file).is_ok() || !file.exists();
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, agent_plist(&exe))).is_ok()
}

pub fn toast(title: String, text: String) {
    std::thread::spawn(move || notify_rust::Notification::new().summary(&title).body(&text).show().map(drop));
}

pub fn listening_ports(pid: u32) -> Vec<u16> {
    let out = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-a", "-p", &pid.to_string(), "-iTCP", "-sTCP:LISTEN", "-Fn"])
        .output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.lines().filter_map(|l| l.strip_prefix('n')?.rsplit(':').next()?.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_plist_escapes_the_path() {
        assert!(agent_plist(Path::new("/Apps/A & B/rustify")).contains("<string>/Apps/A &amp; B/rustify</string>"));
    }

    #[test]
    #[ignore = "shows a real macOS notification"]
    fn shows_a_notification() {
        notify_rust::Notification::new().summary("Rustify").body("Notification check").show().unwrap();
    }
}
