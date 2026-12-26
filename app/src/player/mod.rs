pub mod pair;
pub mod soloist;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    Play {
        #[serde(skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
    Pause,
    SkipNext,
    AddToQueue { uri: String },
    SkipPrev,
    Seek { position_ms: u64 },
    SetVolume { volume: u8 },
    SetShuffle { enabled: bool },
    SetRepeatContext { enabled: bool },
    SetRepeatTrack { enabled: bool },
    GetQueue {
        #[serde(skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    Activate,
    GetState,
}

impl Command {
    pub fn to_json(&self) -> String {
        let mut v = serde_json::to_value(self).expect("command serialises");
        v.as_object_mut()
            .expect("command is an object")
            .insert("type".into(), "command".into());
        v.to_string()
    }
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Off,
    Context,
    Track,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    #[serde(default)]
    pub position_ms: f64,
    #[serde(default)]
    pub timestamp_ms: f64,
    #[serde(default)]
    pub speed: f64,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Options {
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: Repeat,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Identity {
    #[serde(default)]
    pub name: String,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Cover {
    pub url: String,
    #[serde(default)]
    pub size: String,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct VisualIdentity {
    #[serde(default)]
    pub cover: Vec<Cover>,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct EntityPlayback {
    #[serde(default)]
    pub duration_ms: f64,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Decorations {
    #[serde(default)]
    pub identity: Option<Identity>,
    #[serde(default)]
    pub visual_identity: Option<VisualIdentity>,
    #[serde(default)]
    pub creators: Vec<Related>,
    #[serde(default)]
    pub parent: Option<Box<Related>>,
    #[serde(default)]
    pub playback: Option<EntityPlayback>,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Related {
    #[serde(default)]
    pub entity: Option<Entity>,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Entity {
    #[serde(default)]
    pub uri: String,
    #[serde(default)]
    pub entity_type: String,
    #[serde(default)]
    pub decorations: Decorations,
}

impl Entity {
    pub fn named(uri: &str, name: &str) -> Self {
        Self {
            uri: uri.to_owned(),
            decorations: Decorations { identity: Some(Identity { name: name.to_owned() }), ..Default::default() },
            ..Default::default()
        }
    }

    pub fn name(&self) -> &str {
        self.decorations.identity.as_ref().map_or("", |i| i.name.as_str())
    }

    pub fn artists(&self) -> String {
        self.decorations
            .creators
            .iter()
            .filter_map(|c| c.entity.as_ref())
            .map(Entity::name)
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn album_uri(&self) -> Option<&str> {
        self.decorations.parent.as_ref()?.entity.as_ref().map(|e| e.uri.as_str()).filter(|u| !u.is_empty())
    }

    pub fn artist_uri(&self) -> Option<&str> {
        self.decorations.creators.iter().filter_map(|c| c.entity.as_ref()).map(|e| e.uri.as_str()).find(|u| !u.is_empty())
    }

    pub fn duration_ms(&self) -> f64 {
        self.decorations.playback.as_ref().map_or(0.0, |p| p.duration_ms)
    }

    pub fn cover(&self, size: &str) -> Option<&str> {
        let covers = &self.decorations.visual_identity.as_ref()?.cover;
        covers
            .iter()
            .find(|c| c.size == size)
            .or_else(|| covers.last())
            .map(|c| c.url.as_str())
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct QueueEntry {
    #[serde(default)]
    pub uid: String,
    #[serde(default)]
    pub source: String,
    pub item: Entity,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
pub struct PlaybackState {
    #[serde(default)]
    pub status: Status,
    #[serde(default)]
    pub item: Option<Entity>,
    #[serde(default)]
    pub context: Option<Entity>,
    #[serde(default)]
    pub position: Position,
    #[serde(default)]
    pub volume: f64,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub options: Options,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    AuthState {
        logged_in: bool,
        #[serde(default)]
        is_active: bool,
        #[serde(default)]
        device_name: String,
    },
    PlaybackState(PlaybackState),
    TrackChanged {
        #[serde(default)]
        item: Option<Entity>,
    },
    PlaybackChanged { status: Status },
    PositionSync { position: Position },
    VolumeChanged { volume: f64 },
    OptionsChanged { options: Options },
    DeviceChanged {
        is_active: bool,
        #[serde(default)]
        device_name: String,
    },
    QueueChanged {
        #[serde(default)]
        upcoming: Vec<QueueEntry>,
    },
    CommandResult { command: String },
    Error { message: String },
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Health {
    Starting,
    Running,
    NotInstalled,
    Expired,
    NoKey,
    Stopped(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(s: &str) -> Event {
        serde_json::from_str(s).unwrap_or_else(|e| panic!("{e}: {s}"))
    }

    #[test]
    fn seek_serialises_to_soloist_envelope() {
        let v: serde_json::Value = serde_json::from_str(&Command::Seek { position_ms: 5000 }.to_json()).unwrap();
        assert_eq!(v, json!({"type":"command","command":"seek","position_ms":5000}));
    }

    #[test]
    fn resume_has_no_uri_and_queue_limit_is_optional() {
        let v: serde_json::Value = serde_json::from_str(&Command::Play { uri: None }.to_json()).unwrap();
        assert_eq!(v, json!({"type":"command","command":"play"}));
        let v: serde_json::Value = serde_json::from_str(&Command::GetQueue { limit: Some(3) }.to_json()).unwrap();
        assert_eq!(v, json!({"type":"command","command":"get_queue","limit":3}));
        let v: serde_json::Value =
            serde_json::from_str(&Command::SetRepeatContext { enabled: true }.to_json()).unwrap();
        assert_eq!(v, json!({"type":"command","command":"set_repeat_context","enabled":true}));
    }

    #[test]
    fn fixture_playback_state_parses() {
        let Event::PlaybackState(s) = parse(include_str!("../../tests/fixtures/playback_state.json")) else {
            panic!("not playback_state")
        };
        assert_eq!(s.status, Status::Playing);
        let item = s.item.expect("item");
        assert_eq!(item.name(), "Nterini 2.0");
        assert_eq!(item.artists(), "Sparrow & Barbossa, Luch, Fatoumata Diawara, Sparrow (CH)");
        assert_eq!(item.duration_ms(), 174763.0);
        assert!(item.cover("small").unwrap().contains("ab67616d00004851"));
        assert_eq!(s.volume, 40.0);
        assert_eq!(s.options.repeat, Repeat::Off);
    }

    #[test]
    fn fixture_trace_lines_parse() {
        let events: Vec<Event> = include_str!("../../tests/fixtures/trace.jsonl")
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| parse(l.split_once(' ').map_or(l, |(_, j)| j)))
            .collect();
        assert!(matches!(events[0], Event::AuthState { logged_in: true, .. }));
        assert!(matches!(events[1], Event::PlaybackState(_)));
    }

    #[test]
    fn documented_events_parse() {
        assert!(matches!(
            parse(r#"{"type":"position_sync","position":{"position_ms":1000,"timestamp_ms":5,"speed":0.0}}"#),
            Event::PositionSync { .. }
        ));
        assert!(matches!(parse(r#"{"type":"track_changed","item":{"uri":"spotify:track:x"}}"#), Event::TrackChanged { item: Some(_) }));
        assert!(matches!(
            parse(r#"{"type":"queue_changed","previous":[],"upcoming":[{"uid":"u","source":"autoplay","item":{"uri":"a"}}]}"#),
            Event::QueueChanged { upcoming } if upcoming.len() == 1
        ));
        assert!(matches!(parse(r#"{"type":"error","message":"no"}"#), Event::Error { .. }));
        assert!(matches!(parse(r#"{"type":"something_new","x":1}"#), Event::Other));
    }
}
