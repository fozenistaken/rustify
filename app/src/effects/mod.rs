pub mod booth;
pub mod dsp;
pub mod midi;
pub mod recorder;
pub mod script;
#[cfg(any(test, target_os = "macos"))]
mod resample;
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(target_os = "windows", path = "windows.rs")]
mod sound;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

use booth::Booth;
use dsp::{BARS, Frame, Params, Rack};

pub use sound::available;

const STOP_WAIT: Duration = Duration::from_millis(600);

struct Shared {
    params: Mutex<Params>,
    booth: Mutex<Option<Box<Booth>>>,
    bars: Mutex<[f32; BARS]>,
    armed: AtomicBool,
    running: AtomicBool,
    deaf: AtomicBool,
    player: AtomicU32,
    worker: OnceLock<Thread>,
    phones: Mutex<Option<String>>,
}

static SHARED: Shared = Shared {
    params: Mutex::new(Params { pads: [false; 6], filter: 0., eq: [0.; dsp::BANDS.len()], levels: [0.; 6] }),
    booth: Mutex::new(None),
    bars: Mutex::new([0.; BARS]),
    armed: AtomicBool::new(false),
    running: AtomicBool::new(false),
    deaf: AtomicBool::new(false),
    player: AtomicU32::new(0),
    worker: OnceLock::new(),
    phones: Mutex::new(None),
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn wake() {
    SHARED.worker.get_or_init(sound::start).unpark();
}

fn mixed(rack: &mut Rack, sound: impl Iterator<Item = Frame>, level: f32, mut play: impl FnMut(Frame, Option<Frame>)) {
    let mut params = *lock(&SHARED.params);
    let mut booth = lock(&SHARED.booth);
    if let Some(b) = booth.as_deref_mut() {
        b.block();
        params = b.effects(&params);
    }
    let at_level = |x: Frame| x.map(|v| v * level);
    for x in sound {
        match booth.as_deref_mut() {
            Some(b) => {
                let y = rack.run(b.run(x), &params);
                play(at_level(b.loud(y)), Some(at_level(b.phones_loud())));
            }
            None => play(at_level(rack.run(x, &params)), None),
        }
    }
}

pub fn set(params: Params) {
    *lock(&SHARED.params) = params;
}

pub fn set_phones(device: Option<String>) {
    *lock(&SHARED.phones) = device;
}

pub fn outputs() -> Vec<(String, String)> {
    std::thread::spawn(sound::outputs).join().unwrap_or_default()
}

pub fn arm(on: bool) {
    if available() && SHARED.armed.swap(on, Ordering::Relaxed) != on {
        wake();
    }
}

pub fn open_booth(booth: Option<Booth>) {
    let old = std::mem::replace(&mut *lock(&SHARED.booth), booth.map(Box::new));
    drop(old);
}

pub fn booth<T>(f: impl FnOnce(&mut Booth) -> T) -> Option<T> {
    lock(&SHARED.booth).as_deref_mut().map(f)
}

pub fn bars() -> [f32; BARS] {
    *lock(&SHARED.bars)
}

pub fn player_started(pid: Option<u32>) {
    SHARED.player.store(pid.unwrap_or(0), Ordering::Relaxed);
    #[cfg(target_os = "windows")]
    if sound::left_quiet() {
        wake();
    }
}

pub fn deaf() -> bool {
    SHARED.deaf.load(Ordering::Relaxed)
}

pub fn stop() {
    arm(false);
    let since = Instant::now();
    while SHARED.running.load(Ordering::Acquire) && since.elapsed() < STOP_WAIT {
        std::thread::sleep(Duration::from_millis(5));
    }
}
