use gpui::{Rgba, rgb, rgba};

pub fn base() -> Rgba { rgb(0x000000) }
pub fn panel() -> Rgba { rgb(0x121212) }
pub fn raised() -> Rgba { rgb(0x1f1f1f) }
pub fn selected() -> Rgba { rgb(0x2a2a2a) }
pub fn card() -> Rgba { rgb(0x1a1a1a) }
pub fn bar() -> Rgba { rgb(0x181818) }
pub fn track() -> Rgba { rgb(0x3a3a3a) }
pub fn text() -> Rgba { rgb(0xffffff) }
pub fn text_2() -> Rgba { rgb(0xb3b3b3) }
pub fn text_3() -> Rgba { rgb(0xa7a7a7) }
pub fn accent() -> Rgba { rgb(0x1ed760) }
pub fn on_accent() -> Rgba { rgb(0x000000) }
pub fn danger() -> Rgba { rgb(0xc42b1c) }
pub fn danger_text() -> Rgba { rgb(0xff6b5e) }
pub fn selection() -> Rgba { rgba(0x1ed76055) }

#[cfg(target_os = "windows")]
pub const FONT: &str = "Segoe UI";
#[cfg(target_os = "macos")]
pub const FONT: &str = ".SystemUIFont";

