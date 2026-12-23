use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Rustify";
pub const APP_ID: &str = "Rustify.Desktop";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn reg(args: &[&str]) -> bool {
    Command::new("reg")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

fn run_value(exe: &std::path::Path) -> String {
    format!("\"{}\"", exe.display())
}

pub fn data_root() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

pub fn set(on: bool) -> bool {
    if !on {
        return reg(&["delete", RUN_KEY, "/v", VALUE, "/f"]) || !reg(&["query", RUN_KEY, "/v", VALUE]);
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    reg(&["add", RUN_KEY, "/v", VALUE, "/t", "REG_SZ", "/d", &run_value(&exe), "/f"])
}

pub fn register_app_id() -> bool {
    let key = format!(r"HKCU\Software\Classes\AppUserModelId\{APP_ID}");
    reg(&["add", &key, "/v", "DisplayName", "/t", "REG_SZ", "/d", "Rustify", "/f"])
}

pub fn toast(title: String, text: String) {
    std::thread::spawn(move || {
        register_app_id();
        let _ = tauri_winrt_notification::Toast::new(APP_ID).title(&title).text1(&text).sound(None).show();
    });
}

pub fn listening_ports(pid: u32) -> Vec<u16> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    let read = |buf: *mut std::ffi::c_void, size: &mut u32| unsafe {
        GetExtendedTcpTable(buf, size, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_LISTENER, 0)
    };
    let mut size = 0;
    read(std::ptr::null_mut(), &mut size);
    size += 4096;
    let mut table = vec![0u32; size as usize / 4];
    if read(table.as_mut_ptr().cast(), &mut size) != 0 {
        return Vec::new();
    }
    let rows: &[MIB_TCPROW_OWNER_PID] = unsafe {
        let head = table.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
        std::slice::from_raw_parts((&raw const (*head).table).cast(), (*head).dwNumEntries as usize)
    };
    rows.iter().filter(|r| r.dwOwningPid == pid).map(|r| u16::from_be(r.dwLocalPort as u16)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_value_quotes_paths_with_spaces() {
        assert_eq!(run_value(std::path::Path::new(r"C:\Program Files\Rustify\rustify.exe")), r#""C:\Program Files\Rustify\rustify.exe""#);
    }

    #[test]
    #[ignore = "shows a real Windows notification"]
    fn shows_a_toast() {
        assert!(register_app_id());
        tauri_winrt_notification::Toast::new(APP_ID).title("Rustify").text1("Notification check").sound(None).show().unwrap();
    }
}
