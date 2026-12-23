use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::Thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use wasapi::{AudioClient, AudioRenderClient, DeviceEnumerator, Direction, Handle, SampleType, StreamMode, WaveFormat, initialize_mta};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW};
use windows::core::{Interface, w};

use super::dsp::{RATE, Rack};
use super::{SHARED, lock};

const QUIET: f32 = 1e-5;
const LOUD_PEAK: f32 = 4. * QUIET;
const FRAME: usize = 8;
const PRIME: usize = RATE / 50;
const TOO_LATE: usize = RATE / 10;
const SETTLE: Duration = Duration::from_millis(60);
const CHECK: Duration = Duration::from_millis(20);
const LOOK: Duration = Duration::from_millis(250);

fn note() -> Option<PathBuf> {
    crate::system::app_dir().map(|d| d.join("player-volume"))
}

fn noted() -> Option<f32> {
    let level: f32 = std::fs::read_to_string(note()?).ok()?.trim().parse().ok()?;
    (0. ..=1.).contains(&level).then_some(level)
}

fn write_note(level: Option<f32>) {
    let Some(path) = note() else { return };
    match level {
        Some(v) => {
            let _ = path.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(path, v.to_string());
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn left_quiet() -> bool {
    noted().is_some()
}

fn family(pid: u32) -> Vec<u32> {
    let mut all = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return vec![pid] };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            all.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    let mut found = vec![pid];
    let mut at = 0;
    while at < found.len() {
        let parent = found[at];
        found.extend(all.iter().filter(|(p, up)| *up == parent && !found.contains(p)).map(|(p, _)| *p).collect::<Vec<_>>());
        at += 1;
    }
    found
}

fn volumes(pid: u32) -> windows::core::Result<Vec<ISimpleAudioVolume>> {
    let pids = family(pid);
    let mut found = Vec::new();
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let active = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..active.GetCount()? {
            let manager: IAudioSessionManager2 = active.Item(i)?.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for k in 0..sessions.GetCount()? {
                let session: IAudioSessionControl2 = sessions.GetSession(k)?.cast()?;
                if session.GetProcessId().is_ok_and(|p| pids.contains(&p)) {
                    found.push(session.cast()?);
                }
            }
        }
    }
    Ok(found)
}

fn restore(sessions: &[ISimpleAudioVolume], level: f32) -> bool {
    let back = sessions.iter().filter(|s| unsafe { s.SetMasterVolume(level, std::ptr::null()) }.is_ok()).count() > 0;
    if back {
        write_note(None);
    }
    back
}

struct Hold {
    level: AtomicU32,
    ready: AtomicBool,
    done: AtomicBool,
}

impl Hold {
    fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    fn keep_quiet(&self, pid: u32) {
        let _ = initialize_mta().ok();
        let mut sessions = Vec::new();
        let mut looked: Option<Instant> = None;
        let mut changed = Instant::now();
        while !self.done.load(Ordering::Relaxed) {
            if looked.is_none_or(|t| t.elapsed() > LOOK) {
                sessions = volumes(pid).unwrap_or_default();
                looked = Some(Instant::now());
            }
            for s in &sessions {
                let Ok(now) = (unsafe { s.GetMasterVolume() }) else { continue };
                if (now - QUIET).abs() < QUIET / 2. {
                    continue;
                }
                self.ready.store(false, Ordering::Relaxed);
                self.level.store(now.to_bits(), Ordering::Relaxed);
                write_note(Some(now));
                let _ = unsafe { s.SetMasterVolume(QUIET, std::ptr::null()) };
                changed = Instant::now();
            }
            if !sessions.is_empty() && changed.elapsed() > SETTLE {
                self.ready.store(true, Ordering::Relaxed);
            }
            std::thread::sleep(CHECK);
        }
        restore(&volumes(pid).unwrap_or(sessions), self.level());
    }
}

fn wanted(pid: u32) -> bool {
    SHARED.armed.load(Ordering::Relaxed) && SHARED.player.load(Ordering::Relaxed) == pid
}

pub fn outputs() -> Vec<(String, String)> {
    let _ = initialize_mta().ok();
    let devices = DeviceEnumerator::new().and_then(|e| e.get_device_collection(Direction::Render));
    let Ok(devices) = devices else { return Vec::new() };
    (0..devices.get_nbr_devices().unwrap_or(0))
        .filter_map(|i| {
            let device = devices.get_device_at_index(i).ok()?;
            Some((device.get_id().ok()?, device.get_friendlyname().ok()?))
        })
        .collect()
}

struct Phones {
    client: AudioClient,
    sink: AudioRenderClient,
    _played: Handle,
    ready: VecDeque<u8>,
    playing: bool,
}

impl Phones {
    fn open(device: &str) -> Result<Self> {
        let mut client = DeviceEnumerator::new()?.get_device(device)?.get_iaudioclient()?;
        let format = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
        client.initialize_client(&format, Direction::Render, StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 }, None)?;
        let (played, sink) = (client.set_get_eventhandle()?, client.get_audiorenderclient()?);
        Ok(Self { client, sink, _played: played, ready: VecDeque::new(), playing: false })
    }

    fn write(&mut self) -> Result<()> {
        if self.ready.len() > TOO_LATE * FRAME {
            self.ready.drain(..self.ready.len() - PRIME * FRAME);
        }
        if !self.playing && self.ready.len() < PRIME * FRAME {
            return Ok(());
        }
        let room = self.client.get_available_space_in_frames()? as usize;
        self.sink.write_to_device_from_deque(room.min(self.ready.len() / FRAME), &mut self.ready, None)?;
        if !self.playing {
            self.client.start_stream()?;
            self.playing = true;
        }
        Ok(())
    }
}

fn stream(pid: u32, hold: &Hold) -> Result<()> {
    let format = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
    let mode = || StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 };
    let mut input = AudioClient::new_application_loopback_client(pid, true)?;
    input.initialize_client(&format, Direction::Capture, mode(), None)?;
    let (heard, source) = (input.set_get_eventhandle()?, input.get_audiocaptureclient()?);
    let mut output = AudioClient::new_default_device_client(Direction::Render)?;
    output.initialize_client(&format, Direction::Render, mode(), None)?;
    let (_played, sink) = (output.set_get_eventhandle()?, output.get_audiorenderclient()?);
    input.start_stream()?;

    let mut rack = Box::new(Rack::new());
    let (mut raw, mut ready) = (VecDeque::new(), VecDeque::new());
    let mut playing = false;
    let (mut chosen, mut phones) = (None, None::<Phones>);
    while wanted(pid) {
        let choice = lock(&SHARED.phones).clone();
        if choice != chosen {
            phones = choice.as_deref().and_then(|d| Phones::open(d).ok());
            chosen = choice;
        }
        let _ = heard.wait_for_event(100);
        while source.get_next_packet_size()?.unwrap_or(0) > 0 {
            raw.clear();
            source.read_from_device_to_deque(&mut raw)?;
            let bytes = raw.make_contiguous();
            let samples = || bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b));
            let peak = samples().map(f32::abs).fold(0., f32::max);
            let heard = peak < LOUD_PEAK && hold.ready.load(Ordering::Relaxed);
            let gain = if heard { 1. / QUIET } else { 0. };
            let level = hold.level();
            let mut params = *lock(&SHARED.params);
            let mut booth = lock(&SHARED.booth);
            if let Some(b) = booth.as_deref_mut() {
                b.block();
                params = b.effects(&params);
            }
            let mut sound = samples();
            while let (Some(l), Some(r)) = (sound.next(), sound.next()) {
                let x = [l * gain, r * gain];
                let [l, r] = match booth.as_deref_mut() {
                    Some(b) => {
                        let y = rack.run(b.run(x), &params);
                        if let Some(p) = &mut phones {
                            p.ready.extend(b.phones_loud().map(|v| v * level).iter().flat_map(|v| v.to_le_bytes()));
                        }
                        b.loud(y)
                    }
                    None => rack.run(x, &params),
                }
                .map(|v| v * level);
                ready.extend(l.to_le_bytes());
                ready.extend(r.to_le_bytes());
            }
        }
        *lock(&SHARED.bars) = rack.bars();
        if phones.as_mut().is_some_and(|p| p.write().is_err()) {
            phones = None;
        }
        if ready.len() > TOO_LATE * FRAME {
            ready.drain(..ready.len() - PRIME * FRAME);
        }
        if !playing && ready.len() < PRIME * FRAME {
            continue;
        }
        let room = output.get_available_space_in_frames()? as usize;
        sink.write_to_device_from_deque(room.min(ready.len() / FRAME), &mut ready, None)?;
        if !playing {
            output.start_stream()?;
            playing = true;
        }
    }
    Ok(())
}

fn work() {
    let _ = initialize_mta().ok();
    loop {
        let pid = SHARED.player.load(Ordering::Relaxed);
        if pid == 0 || !SHARED.armed.load(Ordering::Relaxed) {
            match noted() {
                Some(level) if pid != 0 && restore(&volumes(pid).unwrap_or_default(), level) => {}
                Some(_) => std::thread::park_timeout(Duration::from_secs(1)),
                None if SHARED.armed.load(Ordering::Relaxed) => std::thread::park_timeout(Duration::from_millis(200)),
                None => std::thread::park(),
            }
            continue;
        }
        SHARED.running.store(true, Ordering::Release);
        let hold = Hold { level: AtomicU32::new(noted().unwrap_or(1.).to_bits()), ready: AtomicBool::new(false), done: AtomicBool::new(false) };
        let ended = std::thread::scope(|s| {
            s.spawn(|| hold.keep_quiet(pid));
            let mut task = 0;
            let fast = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) };
            let ended = stream(pid, &hold);
            if let Ok(h) = fast {
                let _ = unsafe { AvRevertMmThreadCharacteristics(h) };
            }
            hold.done.store(true, Ordering::Relaxed);
            ended
        });
        lock(&SHARED.bars).fill(0.);
        SHARED.running.store(false, Ordering::Release);
        if ended.is_err() {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

pub fn start() -> Thread {
    std::thread::Builder::new().name("effects".into()).spawn(work).expect("effects thread").thread().clone()
}

#[cfg(test)]
mod tests {
    use super::super::dsp::{Pad, Params};
    use super::*;

    const HZ: f64 = 3000.;
    const LEVEL: f64 = 0.01;

    fn write_tone(path: &std::path::Path) {
        let samples: Vec<u8> = (0..RATE * 20)
            .flat_map(|n| {
                let v = ((n as f64 * HZ / RATE as f64 * std::f64::consts::TAU).sin() * LEVEL * 32767.) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect();
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + samples.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1u16, 2].map(u16::to_le_bytes).concat());
        wav.extend([RATE as u32, RATE as u32 * 4].map(u32::to_le_bytes).concat());
        wav.extend([4u16, 16].map(u16::to_le_bytes).concat());
        wav.extend(b"data");
        wav.extend((samples.len() as u32).to_le_bytes());
        wav.extend(samples);
        std::fs::write(path, wav).unwrap();
    }

    fn our_level(ms: u64) -> f64 {
        let format = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
        let mut client = AudioClient::new_application_loopback_client(std::process::id(), true).unwrap();
        client.initialize_client(&format, Direction::Capture, StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 }, None).unwrap();
        let (event, source) = (client.set_get_eventhandle().unwrap(), client.get_audiocaptureclient().unwrap());
        client.start_stream().unwrap();
        let mut bytes = VecDeque::new();
        let since = Instant::now();
        while since.elapsed() < Duration::from_millis(ms) {
            let _ = event.wait_for_event(100);
            while source.get_next_packet_size().unwrap().unwrap_or(0) > 0 {
                source.read_from_device_to_deque(&mut bytes).unwrap();
            }
        }
        let bytes = bytes.make_contiguous();
        let left: Vec<f64> = bytes.as_chunks::<4>().0.iter().step_by(2).map(|b| f64::from(f32::from_le_bytes(*b))).collect();
        let part = &left[left.len() / 4..];
        (part.iter().map(|v| v * v).sum::<f64>() / part.len() as f64 * 2.).sqrt()
    }

    #[test]
    #[ignore = "opens every real speaker and headphone output and plays silence on it"]
    fn headphones_open_on_every_output() {
        let outputs = outputs();
        assert!(!outputs.is_empty());
        for (id, name) in outputs {
            let mut phones = Phones::open(&id).unwrap_or_else(|e| panic!("{name}: {e}"));
            for _ in 0..20 {
                phones.ready.extend(std::iter::repeat_n(0, PRIME * FRAME));
                phones.write().unwrap();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(phones.playing, "{name}");
        }
    }

    #[test]
    #[ignore = "plays a very quiet tone on the real speakers for about 8 seconds"]
    fn another_program_is_replaced_by_its_changed_copy() {
        let _ = initialize_mta().ok();
        let root = std::env::temp_dir().join(format!("rustify-test-effects-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        unsafe { std::env::set_var("RUSTIFY_DATA_ROOT", &root) };
        let wav = root.join("tone.wav");
        write_tone(&wav);
        let script = format!("(New-Object Media.SoundPlayer '{}').PlaySync()", wav.display());
        let mut player = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).spawn().unwrap();
        let pid = player.id();
        let since = Instant::now();
        while volumes(pid).unwrap().is_empty() {
            assert!(since.elapsed() < Duration::from_secs(8), "the tone never started");
            std::thread::sleep(Duration::from_millis(50));
        }
        let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
        let volume = || unsafe { volumes(pid).unwrap()[0].GetMasterVolume().unwrap() };
        let set_volume = |v: f32| unsafe { volumes(pid).unwrap()[0].SetMasterVolume(v, std::ptr::null()).unwrap() };
        set_volume(1.);
        super::super::player_started(Some(pid));
        super::super::arm(true);
        pause(700);
        assert!((volume() - QUIET).abs() < QUIET / 2. && left_quiet());
        let plain = our_level(500);
        let mut p = Params::default();
        p.pads[Pad::Underwater as usize] = true;
        super::super::set(p);
        pause(900);
        let under = our_level(500);
        super::super::set(Params::default());
        set_volume(0.5);
        pause(1500);
        let half = our_level(500);
        let quiet_again = volume();
        super::super::stop();
        let (after, note_left) = (volume(), left_quiet());
        write_note(Some(0.25));
        set_volume(QUIET);
        super::super::player_started(Some(pid));
        pause(400);
        let healed = volume();
        set_volume(1.);
        player.kill().unwrap();
        player.wait().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        println!("plain {plain:.5} underwater {under:.6} half {half:.5} after {after} healed {healed}");
        assert!((plain - LEVEL).abs() < LEVEL * 0.03);
        assert!(under < LEVEL / 20.);
        assert!((half - LEVEL / 2.).abs() < LEVEL * 0.03, "a change in the Windows mixer is followed");
        assert!(quiet_again < 2. * QUIET);
        assert!((after - 0.5).abs() < 0.01 && !note_left, "the player's own volume comes back");
        assert!((healed - 0.25).abs() < 0.01, "a player left quiet by a crash is healed");
    }
}
