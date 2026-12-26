use crate::nav::Route;
use crate::player::{Command, Entity, Event, Health, Position, QueueEntry, Repeat, Status};

#[derive(Debug, Clone)]
pub struct Playback {
    pub health: Health,
    pub logged_in: Option<bool>,
    pub pairing_ended: bool,
    pub is_active: bool,
    pub status: Status,
    pub item: Option<Entity>,
    pub context: Option<Entity>,
    pub position: Position,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub upcoming: Vec<QueueEntry>,
    pub saved: Option<bool>,
    pub signed_in: Option<bool>,
    pub auth_error: Option<String>,
    pub device_name: String,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            health: Health::Starting,
            logged_in: None,
            pairing_ended: false,
            is_active: false,
            status: Status::Idle,
            item: None,
            context: None,
            position: Position::default(),
            volume: 40,
            shuffle: false,
            repeat: Repeat::Off,
            upcoming: Vec::new(),
            saved: None,
            signed_in: None,
            auth_error: None,
            device_name: String::new(),
        }
    }
}

const MADE_BY_SPOTIFY: &str = "spotify:playlist:37i9dQZF1";

fn is_liked(list: &Entity) -> bool {
    Route::from_uri(&list.uri) == Some(Route::Liked) || (list.uri.starts_with(MADE_BY_SPOTIFY) && list.name() == "Liked Songs")
}

fn volume_u8(v: f64) -> u8 {
    v.round().clamp(0.0, 100.0) as u8
}

impl Playback {
    pub fn uri(&self) -> Option<&str> {
        self.item.as_ref().map(|i| i.uri.as_str()).filter(|u| !u.is_empty())
    }

    pub fn duration_ms(&self) -> f64 {
        self.item.as_ref().map_or(0.0, Entity::duration_ms)
    }

    fn set_device(&mut self, name: String) {
        if !name.is_empty() {
            self.device_name = name;
        }
    }

    pub fn is_this_device(&self, name: &str) -> bool {
        name == crate::web_api::library::DEVICE_NAME || (!self.device_name.is_empty() && name == self.device_name)
    }

    pub fn playing(&self) -> bool {
        matches!(self.status, Status::Playing | Status::Buffering)
    }

    pub fn plays_from(&self, list: &str) -> bool {
        let liked = Route::from_uri(list) == Some(Route::Liked);
        self.status != Status::Idle && self.context.as_ref().is_some_and(|c| !c.uri.is_empty() && (c.uri == list || (liked && is_liked(c))))
    }

    pub fn apply(&mut self, ev: Event) -> bool {
        let before = self.uri().map(str::to_owned);
        match ev {
            Event::AuthState { logged_in, is_active, device_name } => {
                self.set_device(device_name);
                self.logged_in = Some(logged_in);
                self.is_active = is_active;
            }
            Event::PlaybackState(s) => {
                self.status = s.status;
                self.item = s.item;
                self.context = s.context;
                self.position = s.position;
                self.volume = volume_u8(s.volume);
                self.is_active = s.is_active;
                self.shuffle = s.options.shuffle;
                self.repeat = s.options.repeat;
                self.logged_in = Some(true);
            }
            Event::TrackChanged { item } => self.item = item,
            Event::PlaybackChanged { status } => self.status = status,
            Event::PositionSync { position } => self.position = position,
            Event::VolumeChanged { volume } => self.volume = volume_u8(volume),
            Event::OptionsChanged { options } => {
                self.shuffle = options.shuffle;
                self.repeat = options.repeat;
            }
            Event::DeviceChanged { is_active, device_name } => {
                self.is_active = is_active;
                self.set_device(device_name);
            }
            Event::QueueChanged { upcoming } => self.upcoming = upcoming,
            Event::CommandResult { .. } | Event::Error { .. } | Event::Other => {}
        }
        let changed = self.uri().map(str::to_owned) != before;
        if changed {
            self.saved = None;
        }
        changed
    }

    pub fn position_at(&self, now_ms: f64) -> f64 {
        let p = self.position;
        let moving = self.status == Status::Playing && p.speed > 0.0;
        let pos = if moving { p.position_ms + (now_ms - p.timestamp_ms).max(0.0) * p.speed } else { p.position_ms };
        let dur = self.duration_ms();
        if dur > 0.0 { pos.clamp(0.0, dur) } else { pos.max(0.0) }
    }

    pub fn set_playing(&mut self, playing: bool, now_ms: f64) -> Vec<Command> {
        let pos = self.position_at(now_ms);
        self.position = Position { position_ms: pos, timestamp_ms: now_ms, speed: if playing { 1.0 } else { 0.0 } };
        self.status = if playing { Status::Playing } else { Status::Paused };
        match (playing, self.is_active) {
            (false, _) => vec![Command::Pause],
            (true, true) => vec![Command::Play { uri: None }],
            (true, false) => {
                self.is_active = true;
                vec![Command::Activate, Command::Play { uri: None }]
            }
        }
    }

    pub fn seek(&mut self, fraction: f32, now_ms: f64) -> Command {
        let ms = (self.duration_ms() * f64::from(fraction.clamp(0.0, 1.0))).round();
        self.position = Position { position_ms: ms, timestamp_ms: now_ms, speed: self.position.speed };
        Command::Seek { position_ms: ms as u64 }
    }

    pub fn seek_by(&mut self, ms: f64, now_ms: f64) -> Option<Command> {
        let duration = self.duration_ms();
        (duration > 0.).then(|| self.seek(((self.position_at(now_ms) + ms) / duration) as f32, now_ms))
    }

    pub fn toggle_shuffle(&mut self) -> Command {
        self.shuffle = !self.shuffle;
        Command::SetShuffle { enabled: self.shuffle }
    }

    pub fn cycle_repeat(&mut self) -> Vec<Command> {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::Context,
            Repeat::Context => Repeat::Track,
            Repeat::Track | Repeat::Unknown => Repeat::Off,
        };
        let (track, context) = match self.repeat {
            Repeat::Context => (false, true),
            Repeat::Track => (true, false),
            _ => (false, false),
        };
        if track {
            vec![Command::SetRepeatContext { enabled: false }, Command::SetRepeatTrack { enabled: true }]
        } else {
            vec![Command::SetRepeatTrack { enabled: false }, Command::SetRepeatContext { enabled: context }]
        }
    }
}

pub fn fmt_time(ms: f64) -> String {
    let s = (ms / 1000.0).floor().max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Playback {
        let mut p = Playback::default();
        let ev: Event = serde_json::from_str(include_str!("../tests/fixtures/playback_state.json")).unwrap();
        assert!(p.apply(ev));
        p
    }

    #[test]
    fn playback_state_fills_the_model() {
        let p = fixture();
        assert!(p.playing());
        assert_eq!(p.item.as_ref().unwrap().name(), "Nterini 2.0");
        assert_eq!(p.volume, 40);
        assert_eq!(p.saved, None);
    }

    #[test]
    fn a_list_is_known_by_its_uri_and_liked_songs_by_every_uri_spotify_gives_it() {
        let from = |uri: &str, name: &str| Playback { status: Status::Paused, context: Some(Entity::named(uri, name)), ..Default::default() };
        let (liked, mix) = ("spotify:user:me:collection", "spotify:playlist:37i9dQZF1Fabc");
        assert!(from("spotify:playlist:p", "P").plays_from("spotify:playlist:p"));
        assert!(!from("spotify:playlist:p", "P").plays_from("spotify:playlist:q"));
        assert!(from(liked, "").plays_from(liked));
        assert!(from(mix, "Liked Songs").plays_from(liked));
        assert!(!from(mix, "Your Top Songs").plays_from(liked));
        assert!(!from("spotify:playlist:mine", "Liked Songs").plays_from(liked), "a playlist somebody gave that name");
        assert!(!Playback { status: Status::Idle, ..from(liked, "") }.plays_from(liked));
        assert!(!Playback::default().plays_from(""));
    }

    #[test]
    fn position_advances_only_while_playing_and_clamps() {
        let mut p = fixture();
        let t = p.position.timestamp_ms;
        let at = p.position.position_ms;
        assert_eq!(p.position_at(t + 1000.0), at + 1000.0);
        assert_eq!(p.position_at(t + 1e9), p.duration_ms());
        let cmds = p.set_playing(false, t + 500.0);
        assert_eq!(cmds, vec![Command::Pause]);
        assert_eq!(p.position_at(t + 5000.0), at + 500.0);
    }

    #[test]
    fn own_device_is_known_by_the_name_soloist_reports() {
        let mut p = Playback::default();
        assert!(p.is_this_device("Rustify"));
        assert!(!p.is_this_device("Rustify test"));
        p.apply(Event::AuthState { logged_in: true, is_active: true, device_name: "Rustify test".into() });
        assert!(p.is_this_device("Rustify test"));
        p.apply(Event::DeviceChanged { is_active: false, device_name: String::new() });
        assert!(p.is_this_device("Rustify test"));
        assert!(!p.is_this_device("Phone"));
    }

    #[test]
    fn play_on_inactive_device_activates_first() {
        let mut p = fixture();
        p.is_active = false;
        assert_eq!(p.set_playing(true, 0.0), vec![Command::Activate, Command::Play { uri: None }]);
        assert!(p.is_active);
    }

    #[test]
    fn repeat_cycles_with_documented_command_order() {
        let mut p = Playback::default();
        assert_eq!(p.cycle_repeat(), vec![Command::SetRepeatTrack { enabled: false }, Command::SetRepeatContext { enabled: true }]);
        assert_eq!(p.cycle_repeat(), vec![Command::SetRepeatContext { enabled: false }, Command::SetRepeatTrack { enabled: true }]);
        assert_eq!(p.cycle_repeat(), vec![Command::SetRepeatTrack { enabled: false }, Command::SetRepeatContext { enabled: false }]);
        assert_eq!(p.repeat, Repeat::Off);
    }

    #[test]
    fn seek_maps_fraction_to_ms() {
        let mut p = fixture();
        assert_eq!(p.seek(0.5, 0.0), Command::Seek { position_ms: 87382 });
        assert_eq!(p.seek(2.0, 0.0), Command::Seek { position_ms: 174763 });
    }

    #[test]
    fn seek_by_moves_from_the_current_position_and_stays_in_the_song() {
        let mut p = fixture();
        p.seek(0.5, 0.0);
        p.set_playing(false, 0.0);
        assert_eq!(p.seek_by(5000., 0.0), Some(Command::Seek { position_ms: 92382 }));
        assert_eq!(p.seek_by(-500_000., 0.0), Some(Command::Seek { position_ms: 0 }));
        assert_eq!(Playback::default().seek_by(5000., 0.0), None);
    }

    #[test]
    fn same_track_event_keeps_saved_flag() {
        let mut p = fixture();
        p.saved = Some(true);
        let again: Event = serde_json::from_str(include_str!("../tests/fixtures/playback_state.json")).unwrap();
        assert!(!p.apply(again));
        assert_eq!(p.saved, Some(true));
    }

    #[test]
    fn time_format() {
        assert_eq!(fmt_time(219611.0), "3:39");
        assert_eq!(fmt_time(5000.0), "0:05");
    }
}
