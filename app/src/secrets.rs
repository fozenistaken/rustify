use std::sync::Once;

use keyring_core::Entry;

const SERVICE: &str = "rustify";
const TEST_SERVICE: &str = "rustify-test";
static INIT: Once = Once::new();

#[cfg(target_os = "windows")]
use windows_native_keyring_store::Store;
#[cfg(target_os = "windows")]
const STORE_NAME: &str = "Windows Credential Manager";

#[cfg(target_os = "macos")]
use apple_native_keyring_store::keychain::Store;
#[cfg(target_os = "macos")]
const STORE_NAME: &str = "The macOS Keychain";

fn entry(name: &str) -> Option<Entry> {
    INIT.call_once(|| {
        if let Ok(store) = Store::new() {
            keyring_core::set_default_store(store);
        }
    });
    let service = if crate::system::test_root().is_some() { TEST_SERVICE } else { SERVICE };
    Entry::new(service, name).ok()
}

pub fn load(name: &str) -> Option<String> {
    entry(name)?.get_password().ok()
}

pub fn store(name: &str, value: &str) -> anyhow::Result<()> {
    let e = entry(name).ok_or_else(|| anyhow::anyhow!("{STORE_NAME} is not available"))?;
    e.set_password(value)?;
    Ok(())
}

pub fn delete(name: &str) {
    if let Some(e) = entry(name) {
        let _ = e.delete_credential();
    }
}
