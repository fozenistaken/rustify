use anyhow::Result;
use reqwest::Method;
use serde::Deserialize;

use super::WebApi;
use super::library::DEVICE_NAME;
use crate::player::{
    Command, Cover, Decorations, Entity, EntityPlayback, Identity, Options, Position, Related, Repeat, Status, VisualIdentity,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub device: String,
    pub status: Status,
    pub item: Option<Entity>,
    pub context: Option<Entity>,
    pub position: Position,
    pub volume: Option<u8>,
    pub options: Options,
}

#[derive(Deserialize)]
struct RDevice {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    is_active: bool,
    #[serde(default)]
    volume_percent: Option<u8>,
}

#[derive(Deserialize)]
struct RImage {
    url: String,
    #[serde(default)]
    width: Option<u32>,
}

#[derive(Deserialize)]
struct RRef {
    #[serde(default)]
    uri: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    images: Vec<RImage>,
}

#[derive(Deserialize)]
struct RItem {
    #[serde(default)]
    uri: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    duration_ms: f64,
    #[serde(default)]
    artists: Vec<RRef>,
    #[serde(default)]
    album: Option<RRef>,
    #[serde(default)]
    show: Option<RRef>,
    #[serde(default)]
    images: Vec<RImage>,
}

#[derive(Deserialize)]
struct RState {
    device: RDevice,
    #[serde(default)]
    is_playing: bool,
    #[serde(default)]
    progress_ms: Option<f64>,
    #[serde(default)]
    timestamp: f64,
    #[serde(default)]
    shuffle_state: bool,
    #[serde(default)]
    repeat_state: String,
    #[serde(default)]
    item: Option<RItem>,
    #[serde(default)]
    context: Option<RRef>,
}

fn entity(i: RItem) -> Entity {
    let parent = i.album.as_ref().or(i.show.as_ref());
    let images = parent.map(|p| p.images.as_slice()).filter(|v| !v.is_empty()).unwrap_or(&i.images);
    let mut by_size: Vec<&RImage> = images.iter().collect();
    by_size.sort_by_key(|x| x.width.unwrap_or(0));
    let cover = |size: &str, img: Option<&&RImage>| img.map(|x| Cover { url: x.url.clone(), size: size.into() });
    let covers = [cover("small", by_size.first()), cover("large", by_size.last())].into_iter().flatten().collect();
    Entity {
        uri: i.uri,
        entity_type: "track".into(),
        decorations: Decorations {
            identity: Some(Identity { name: i.name }),
            visual_identity: Some(VisualIdentity { cover: covers }),
            creators: i.artists.iter().map(|a| Related { entity: Some(Entity::named(&a.uri, &a.name)) }).collect(),
            parent: parent.map(|p| Box::new(Related { entity: Some(Entity::named(&p.uri, &p.name)) })),
            playback: Some(EntityPlayback { duration_ms: i.duration_ms }),
        },
    }
}

fn remote(s: RState) -> Remote {
    let repeat = match s.repeat_state.as_str() {
        "context" => Repeat::Context,
        "track" => Repeat::Track,
        _ => Repeat::Off,
    };
    Remote {
        device: s.device.name,
        status: if s.is_playing { Status::Playing } else { Status::Paused },
        item: s.item.map(entity),
        context: s.context.map(|c| Entity::named(&c.uri, &c.name)),
        position: Position { position_ms: s.progress_ms.unwrap_or(0.0), timestamp_ms: s.timestamp, speed: 1.0 },
        volume: s.device.volume_percent,
        options: Options { shuffle: s.shuffle_state, repeat },
    }
}

impl WebApi {
    pub async fn devices(&self) -> Result<Vec<Device>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            devices: Vec<RDevice>,
        }
        let r: R = self.get("/me/player/devices", &[]).await?;
        Ok(r.devices
            .into_iter()
            .filter_map(|d| Some(Device { id: d.id?, name: d.name, kind: d.kind, active: d.is_active }))
            .collect())
    }

    pub async fn transfer(&self, device_id: &str) -> Result<()> {
        let body = serde_json::json!({ "device_ids": [device_id], "play": true });
        self.call(Method::PUT, "/me/player", &[], Some(&body)).await?;
        Ok(())
    }

    pub async fn remote_state(&self) -> Result<Option<Remote>> {
        let res = self.call(Method::GET, "/me/player", &[("additional_types", "episode")], None).await?;
        let bytes = res.bytes().await?;
        if bytes.is_empty() {
            return Ok(None);
        }
        let s: RState = serde_json::from_slice(&bytes)?;
        Ok((s.device.name != DEVICE_NAME).then(|| remote(s)))
    }

    pub async fn remote_command(&self, cmd: &Command) -> Result<()> {
        let on = |b: bool| if b { "true" } else { "false" };
        let (method, path, query): (Method, &str, Vec<(&str, String)>) = match cmd {
            Command::Play { uri: None } => (Method::PUT, "/me/player/play", vec![]),
            Command::Pause => (Method::PUT, "/me/player/pause", vec![]),
            Command::SkipNext => (Method::POST, "/me/player/next", vec![]),
            Command::SkipPrev => (Method::POST, "/me/player/previous", vec![]),
            Command::Seek { position_ms } => (Method::PUT, "/me/player/seek", vec![("position_ms", position_ms.to_string())]),
            Command::SetVolume { volume } => (Method::PUT, "/me/player/volume", vec![("volume_percent", volume.to_string())]),
            Command::SetShuffle { enabled } => (Method::PUT, "/me/player/shuffle", vec![("state", on(*enabled).into())]),
            Command::SetRepeatContext { enabled } => {
                (Method::PUT, "/me/player/repeat", vec![("state", if *enabled { "context" } else { "off" }.into())])
            }
            Command::SetRepeatTrack { enabled } => {
                (Method::PUT, "/me/player/repeat", vec![("state", if *enabled { "track" } else { "off" }.into())])
            }
            Command::AddToQueue { uri } => (Method::POST, "/me/player/queue", vec![("uri", uri.clone())]),
            _ => return Ok(()),
        };
        let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.call(method, path, &query, None).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_state_maps_to_player_entity() {
        let s: RState = serde_json::from_str(
            r#"{"device":{"id":"d","name":"Phone","type":"Smartphone","is_active":true,"volume_percent":70},
                "is_playing":true,"progress_ms":5000,"timestamp":1,"shuffle_state":true,"repeat_state":"track",
                "context":{"uri":"spotify:playlist:p","type":"playlist"},
                "item":{"uri":"spotify:track:t","name":"T","duration_ms":200000,
                  "artists":[{"uri":"spotify:artist:a","name":"A"}],
                  "album":{"uri":"spotify:album:b","name":"B","images":[{"url":"big","width":640},{"url":"small","width":64}]}}}"#,
        )
        .unwrap();
        let r = remote(s);
        assert_eq!(r.context.unwrap().uri, "spotify:playlist:p");
        let item = r.item.unwrap();
        assert_eq!((r.device.as_str(), r.status, r.volume, r.options.repeat), ("Phone", Status::Playing, Some(70), Repeat::Track));
        assert_eq!((item.name(), item.artists().as_str(), item.duration_ms()), ("T", "A", 200000.0));
        assert_eq!((item.cover("small"), item.cover("large")), (Some("small"), Some("big")));
        assert_eq!((item.album_uri(), item.artist_uri()), (Some("spotify:album:b"), Some("spotify:artist:a")));
    }
}
