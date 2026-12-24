use std::time::{Duration, Instant};

use gpui::Context;

use super::{Model, now_ms};
use crate::backend::Request;
use crate::player::{Command, Event, Health, Status};

const TOO_LONG: Duration = Duration::from_secs(12);
const ONE_RESTART_IN: Duration = Duration::from_secs(600);
const WORTH_SEEKING_MS: f64 = 5000.;

#[derive(Debug, PartialEq)]
enum Step {
    Restart,
    Tell,
}

struct Song {
    context: Option<String>,
    uri: String,
    ms: f64,
    volume: u8,
}

#[derive(Default)]
pub struct Stuck {
    since: Option<Instant>,
    told: bool,
    restarted: Option<Instant>,
    resume: Option<Song>,
    seek: Option<(String, f64)>,
}

impl Stuck {
    fn step(&mut self, waiting: bool, may_restart: bool, now: Instant) -> Option<Step> {
        if !waiting {
            (self.since, self.told) = (None, false);
            return None;
        }
        if self.told || now.duration_since(*self.since.get_or_insert(now)) < TOO_LONG {
            return None;
        }
        if may_restart && self.restarted.is_none_or(|t| now.duration_since(t) > ONE_RESTART_IN) {
            (self.since, self.restarted) = (None, Some(now));
            return Some(Step::Restart);
        }
        self.told = true;
        Some(Step::Tell)
    }
}

impl Model {
    pub fn watch_for_stuck_song(&mut self, cx: &mut Context<Self>) {
        let p = &self.playback;
        let (at, long) = (p.position_at(now_ms()), p.duration_ms());
        let ended = long > 0. && at >= long;
        let stands = p.status == Status::Buffering || p.status == Status::Playing && ended;
        let waiting = self.remote.is_none() && p.health == Health::Running && p.is_active && stands;
        let may_restart = self.dj.is_none() && !self.jam_live();
        match self.stuck.step(waiting, may_restart, Instant::now()) {
            Some(Step::Restart) => {
                let next = p.upcoming.first().filter(|_| ended).map(|q| q.item.uri.as_str());
                self.stuck.resume = next.or(p.uri()).map(|uri| Song {
                    context: self.playback.context.as_ref().map(|c| c.uri.clone()).filter(|c| !c.is_empty() && !c.contains(":track:")),
                    uri: uri.to_owned(),
                    ms: if ended { 0. } else { at },
                    volume: p.volume,
                });
                self.playback.health = Health::Starting;
                self.request(Request::RestartPlayer);
                self.show_notice("The song got stuck, so Rustify is restarting its player".into(), cx);
            }
            Some(Step::Tell) => self.show_notice("Spotify is not sending this song. Try another one, or try again in a few minutes".into(), cx),
            None => return,
        }
        cx.notify();
    }

    pub(super) fn resume_after_restart(&mut self, ev: &Event) {
        if self.playback.health == Health::Running
            && matches!(ev, Event::AuthState { logged_in: true, .. })
            && let Some(Song { context, uri, ms, volume }) = self.stuck.resume.take()
        {
            self.stuck.seek = (ms > WORTH_SEEKING_MS).then(|| (uri.clone(), ms));
            let uris = if context.is_none() { vec![uri.clone()] } else { Vec::new() };
            self.send_raw([Command::SetVolume { volume }]);
            self.play_in(context, uris, uri);
        }
    }

    pub(super) fn seek_after_restart(&mut self) {
        if self.playback.status == Status::Playing
            && let Some((uri, ms)) = self.stuck.seek.take()
            && self.playback.uri() == Some(uri.as_str())
        {
            self.seek_raw(ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Msg;
    use crate::player::Entity;
    use crate::player::soloist::Update;
    use gpui::AppContext;

    #[test]
    fn a_stuck_song_restarts_the_player_once_and_then_only_tells() {
        let (mut s, t) = (Stuck::default(), Instant::now());
        let at = |secs| t + Duration::from_secs(secs);
        assert_eq!(s.step(true, true, at(0)), None);
        assert_eq!(s.step(true, true, at(11)), None);
        assert_eq!(s.step(false, true, at(12)), None, "a slow start that works is left alone");
        assert_eq!(s.step(true, true, at(13)), None);
        assert_eq!(s.step(true, true, at(25)), Some(Step::Restart));
        assert_eq!(s.step(true, true, at(30)), None);
        assert_eq!(s.step(true, true, at(42)), Some(Step::Tell), "no restart loop");
        assert_eq!(s.step(true, true, at(80)), None, "told once");
        assert_eq!(s.step(false, true, at(81)), None);
        assert_eq!(s.step(true, true, at(700)), None);
        assert_eq!(s.step(true, true, at(712)), Some(Step::Restart));
    }

    #[test]
    fn decks_and_jams_are_never_restarted() {
        let (mut s, t) = (Stuck::default(), Instant::now());
        s.step(true, false, t);
        assert_eq!(s.step(true, false, t + TOO_LONG), Some(Step::Tell));
    }

    #[gpui::test]
    fn the_same_song_starts_again_in_its_playlist(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = async_channel::unbounded();
        let model = cx.new(|_| Model::new(tx));
        let song = |uri: &str| Some(Entity { uri: uri.into(), ..Default::default() });
        model.update(cx, |m, cx| {
            m.playback.health = Health::Running;
            m.playback.is_active = true;
            m.playback.status = Status::Buffering;
            m.playback.item = song("spotify:track:a");
            m.playback.context = song("spotify:playlist:p");
            m.playback.volume = 13;
            m.stuck.since = Instant::now().checked_sub(TOO_LONG);
            m.watch_for_stuck_song(cx);
            assert!(matches!(rx.try_recv(), Ok(Request::RestartPlayer)));
            let signed_in = || Msg::Player(Update::Event(Event::AuthState { logged_in: true, is_active: false, device_name: String::new() }));
            m.handle(signed_in(), cx);
            assert!(rx.try_recv().is_err(), "the old player's last words do not count");
            m.handle(Msg::Player(Update::Health(Health::Running)), cx);
            m.handle(Msg::Player(Update::Event(Event::VolumeChanged { volume: 40. })), cx);
            m.handle(signed_in(), cx);
            assert!(matches!(rx.try_recv(), Ok(Request::Player(Command::SetVolume { volume: 13 }))), "it is as loud as before");
            let Ok(Request::PlayIn { context, uris, track, .. }) = rx.try_recv() else { panic!("the song was not started again") };
            assert_eq!((context.as_deref(), uris.len(), track.as_str()), (Some("spotify:playlist:p"), 0, "spotify:track:a"));
            m.handle(signed_in(), cx);
            assert!(rx.try_recv().is_err(), "it starts once");
        });
    }

    fn stuck_at(cx: &mut gpui::TestAppContext, status: Status, ms: f64) -> (Option<String>, Option<f64>) {
        let (tx, rx) = async_channel::unbounded();
        let model = cx.new(|_| Model::new(tx));
        model.update(cx, |m, cx| {
            let state = include_str!("../../tests/fixtures/playback_state.json");
            m.handle(Msg::Player(Update::Health(Health::Running)), cx);
            m.handle(Msg::Player(Update::Event(serde_json::from_str(state).unwrap())), cx);
            m.playback.context = Some(Entity { uri: "spotify:album:x".into(), ..Default::default() });
            (m.playback.is_active, m.playback.status) = (true, status);
            m.playback.position = crate::player::Position { position_ms: ms, timestamp_ms: now_ms(), speed: 0. };
            m.playback.upcoming = vec![crate::player::QueueEntry {
                uid: String::new(),
                source: String::new(),
                item: Entity { uri: "spotify:track:next".into(), ..Default::default() },
            }];
            m.stuck.since = Instant::now().checked_sub(TOO_LONG);
            m.watch_for_stuck_song(cx);
            m.handle(Msg::Player(Update::Health(Health::Running)), cx);
            m.handle(Msg::Player(Update::Event(Event::AuthState { logged_in: true, is_active: true, device_name: String::new() })), cx);
            m.handle(Msg::Player(Update::Event(Event::PlaybackChanged { status: Status::Playing })), cx);
            let (mut track, mut seek) = (None, None);
            while let Ok(r) = rx.try_recv() {
                match r {
                    Request::PlayIn { track: t, .. } => track = Some(t),
                    Request::Player(Command::Seek { position_ms }) => seek = Some(position_ms as f64),
                    _ => {}
                }
            }
            (track, seek)
        })
    }

    #[gpui::test]
    fn a_song_stuck_in_the_middle_goes_on_from_there_and_one_stuck_at_its_end_gives_way(cx: &mut gpui::TestAppContext) {
        let (track, seek) = stuck_at(cx, Status::Buffering, 60_000.);
        assert!(track.is_some_and(|t| t != "spotify:track:next"));
        assert_eq!(seek, Some(60_000.));
        assert_eq!(stuck_at(cx, Status::Playing, 1e9), (Some("spotify:track:next".into()), None));
        assert_eq!(stuck_at(cx, Status::Playing, 60_000.), (None, None), "a song that plays is left alone");
        assert_eq!(stuck_at(cx, Status::Paused, 1e9), (None, None));
    }
}
