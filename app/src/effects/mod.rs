pub mod booth;
pub mod dsp;
pub mod midi;
pub mod recorder;
pub mod script;
#[cfg(target_os = "windows")]
mod windows;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

use booth::Booth;
use dsp::{BARS, Params};

pub const AVAILABLE: bool = cfg!(target_os = "windows");
const STOP_WAIT: Duration = Duration::from_millis(600);

struct Shared {
    params: Mutex<Params>,
    booth: Mutex<Option<Box<Booth>>>,
    bars: Mutex<[f32; BARS]>,
    armed: AtomicBool,
    running: AtomicBool,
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
    player: AtomicU32::new(0),
    worker: OnceLock::new(),
    phones: Mutex::new(None),
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn wake() {
    #[cfg(target_os = "windows")]
    SHARED.worker.get_or_init(windows::start).unpark();
}

pub fn set(params: Params) {
    *lock(&SHARED.params) = params;
}

pub fn set_phones(device: Option<String>) {
    *lock(&SHARED.phones) = device;
}

pub fn outputs() -> Vec<(String, String)> {
    #[cfg(target_os = "windows")]
    return std::thread::spawn(windows::outputs).join().unwrap_or_default();
    #[cfg(not(target_os = "windows"))]
    Vec::new()
}

pub fn arm(on: bool) {
    if AVAILABLE && SHARED.armed.swap(on, Ordering::Relaxed) != on {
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
    if windows::left_quiet() {
        wake();
    }
}

pub fn stop() {
    arm(false);
    let since = Instant::now();
    while SHARED.running.load(Ordering::Acquire) && since.elapsed() < STOP_WAIT {
        std::thread::sleep(Duration::from_millis(5));
    }
}
