use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

macro_rules! assets {
    ($($key:literal => $file:literal),* $(,)?) => {
        const ASSETS: &[(&str, &[u8])] = &[$(($key, include_bytes!(concat!("../assets/", $file)))),*];
    };
}

assets!(
    "icons/home.svg" => "icons/home.svg",
    "icons/search.svg" => "icons/search.svg",
    "icons/heart-fill.svg" => "icons/heart-fill.svg",
    "icons/shuffle.svg" => "icons/shuffle.svg",
    "icons/prev.svg" => "icons/prev.svg",
    "icons/next.svg" => "icons/next.svg",
    "icons/play.svg" => "icons/play.svg",
    "icons/pause.svg" => "icons/pause.svg",
    "icons/repeat.svg" => "icons/repeat.svg",
    "icons/repeat-one.svg" => "icons/repeat-one.svg",
    "icons/volume.svg" => "icons/volume.svg",
    "icons/volume-off.svg" => "icons/volume-off.svg",
    "icons/win-min.svg" => "icons/win-min.svg",
    "icons/win-max.svg" => "icons/win-max.svg",
    "icons/win-restore.svg" => "icons/win-restore.svg",
    "icons/win-close.svg" => "icons/win-close.svg",
    "icons/back.svg" => "icons/back.svg",
    "icons/forward.svg" => "icons/forward.svg",
    "icons/chevron-up.svg" => "icons/chevron-up.svg",
    "icons/chevron-down.svg" => "icons/chevron-down.svg",
    "icons/locate.svg" => "icons/locate.svg",
    "icons/panel.svg" => "icons/panel.svg",
    "icons/plus.svg" => "icons/plus.svg",
    "icons/queue.svg" => "icons/queue.svg",
    "icons/devices.svg" => "icons/devices.svg",
    "icons/pin.svg" => "icons/pin.svg",
    "icons/grid.svg" => "icons/grid.svg",
    "icons/list.svg" => "icons/list.svg",
    "icons/recent.svg" => "icons/recent.svg",
    "icons/close.svg" => "icons/close.svg",
    "icons/check.svg" => "icons/check.svg",
    "icons/invite.svg" => "icons/invite.svg",
    "icons/leave.svg" => "icons/leave.svg",
    "icons/external.svg" => "icons/external.svg",
    "icons/like.svg" => "spotify/like-icon-like.svg",
    "icons/liked.svg" => "spotify/like-icon-liked.svg",
    "brand/full-logo.svg" => "spotify/Full_Logo_Green_RGB.svg",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(ASSETS.iter().find(|(p, _)| *p == path).map(|(_, b)| Cow::Borrowed(*b)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ASSETS.iter().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| SharedString::from(*p)).collect())
    }
}
