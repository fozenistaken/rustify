use std::collections::VecDeque;
use std::ffi::{CStr, c_void};
use std::mem::transmute;
use std::ptr::{NonNull, null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use objc2::AnyThread;
use objc2_audio_toolbox::{
    AURenderCallbackStruct, AudioComponentDescription, AudioComponentFindNext, AudioComponentInstanceDispose, AudioComponentInstanceNew,
    AudioOutputUnitStart, AudioOutputUnitStop, AudioUnit, AudioUnitInitialize, AudioUnitRenderActionFlags, AudioUnitSetProperty,
    AudioUnitUninitialize, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitManufacturer_Apple, kAudioUnitProperty_SetRenderCallback,
    kAudioUnitProperty_StreamFormat, kAudioUnitScope_Global, kAudioUnitScope_Input, kAudioUnitSubType_DefaultOutput, kAudioUnitSubType_HALOutput,
    kAudioUnitType_Output,
};
use objc2_core_audio::{
    AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart, AudioDeviceStop,
    AudioHardwareCreateAggregateDevice, AudioHardwareDestroyAggregateDevice, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize,
    AudioObjectID, AudioObjectPropertyAddress, AudioObjectPropertyScope, AudioObjectPropertySelector, CATapDescription, CATapMuteBehavior,
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey, kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePropertyDeviceUID, kAudioDevicePropertyStreams, kAudioHardwarePropertyDevices,
    kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyElementMain, kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, kAudioProcessPropertyPID,
    kAudioStreamPropertyVirtualFormat, kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey,
};
use objc2_core_audio_types::{
    AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_foundation::{NSArray, NSNumber, NSString};

use super::dsp::{Frame, RATE, Rack};
use super::resample::Resampler;
use super::{SHARED, lock, mixed};

const PRIME: usize = RATE / 50;
const TOO_LATE: usize = RATE / 10;
const TURN: Duration = Duration::from_millis(5);
const LOOK: Duration = Duration::from_millis(250);
const NO_SOUND: Duration = Duration::from_millis(60);
const FILL: Duration = Duration::from_millis(10);
const FORMAT_WAIT: Duration = Duration::from_secs(1);
const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;
const NOTHING: AudioObjectID = 0;

static ALLOWED: AtomicBool = AtomicBool::new(false);

type CreateTap = unsafe extern "C-unwind" fn(*const CATapDescription, *mut AudioObjectID) -> i32;
type DestroyTap = unsafe extern "C-unwind" fn(AudioObjectID) -> i32;

fn taps() -> Option<(CreateTap, DestroyTap)> {
    static FOUND: OnceLock<Option<(CreateTap, DestroyTap)>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let find = |name: &CStr| NonNull::new(unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) }).map(NonNull::as_ptr);
        let (create, destroy) = (find(c"AudioHardwareCreateProcessTap")?, find(c"AudioHardwareDestroyProcessTap")?);
        Some(unsafe { (transmute::<*mut c_void, CreateTap>(create), transmute::<*mut c_void, DestroyTap>(destroy)) })
    })
}

pub fn available() -> bool {
    taps().is_some()
}

fn worked(what: &str, status: i32) -> Result<()> {
    ensure!(status == 0, "{what} failed with {status}");
    Ok(())
}

fn address(selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

unsafe fn list<T: Copy>(object: AudioObjectID, selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> Vec<T> {
    let mut at = address(selector, scope);
    let mut size = 0;
    if unsafe { AudioObjectGetPropertyDataSize(object, NonNull::from(&mut at), 0, null(), NonNull::from(&mut size)) } != 0 {
        return Vec::new();
    }
    let mut found = Vec::<T>::with_capacity(size as usize / size_of::<T>());
    size = (found.capacity().min(size as usize / size_of::<T>()) * size_of::<T>()) as u32;
    if size == 0 {
        return found;
    }
    let to = NonNull::new(found.as_mut_ptr()).expect("a vector is never null").cast();
    if unsafe { AudioObjectGetPropertyData(object, NonNull::from(&mut at), 0, null(), NonNull::from(&mut size), to) } == 0 {
        unsafe { found.set_len(size as usize / size_of::<T>()) };
    }
    found
}

fn text(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Option<String> {
    let found = unsafe { list::<*mut CFString>(object, selector, kAudioObjectPropertyScopeGlobal) };
    let owned = unsafe { CFRetained::from_raw(NonNull::new(*found.first()?)?) };
    Some(owned.to_string())
}

fn devices() -> impl Iterator<Item = (AudioObjectID, String)> {
    unsafe { list::<AudioObjectID>(SYSTEM, kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal) }
        .into_iter()
        .filter(|d| !unsafe { list::<AudioObjectID>(*d, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput) }.is_empty())
        .filter_map(|d| Some((d, text(d, kAudioDevicePropertyDeviceUID)?)))
}

pub fn outputs() -> Vec<(String, String)> {
    devices().filter_map(|(d, uid)| Some((uid, text(d, kAudioObjectPropertyName)?))).collect()
}

fn parent(pid: i32) -> i32 {
    let mut info = unsafe { std::mem::zeroed::<libc::proc_bsdinfo>() };
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if got == size { info.pbi_ppid as i32 } else { 0 }
}

fn family(pid: u32) -> Vec<AudioObjectID> {
    let mut all = unsafe { list::<AudioObjectID>(SYSTEM, kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyScopeGlobal) };
    all.retain(|p| {
        let own = unsafe { list::<i32>(*p, kAudioProcessPropertyPID, kAudioObjectPropertyScopeGlobal) };
        own.first().is_some_and(|own| std::iter::successors(Some(*own), |p| Some(parent(*p)).filter(|p| *p > 1)).take(8).any(|p| p == pid as i32))
    });
    all.sort_unstable();
    all
}

fn dictionary(pairs: &[(&CStr, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
    let keys: Vec<_> = pairs.iter().map(|(k, _)| CFString::from_str(&k.to_string_lossy())).collect();
    let keys: Vec<&CFString> = keys.iter().map(|k| &**k).collect();
    let values: Vec<&CFType> = pairs.iter().map(|(_, v)| *v).collect();
    CFDictionary::from_slices(&keys, &values)
}

struct Ear {
    heard: Mutex<Vec<Frame>>,
    worker: Thread,
}

unsafe extern "C-unwind" fn hear(
    _: AudioObjectID,
    _: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    _: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    ear: *mut c_void,
) -> i32 {
    let (ear, input) = unsafe { (&*ear.cast::<Ear>(), input.as_ref()) };
    let buffers = unsafe { std::slice::from_raw_parts(input.mBuffers.as_ptr(), input.mNumberBuffers as usize) };
    let sound = |i: usize| {
        let b = buffers.get(i).filter(|b| !b.mData.is_null() && b.mNumberChannels > 0)?;
        Some((unsafe { std::slice::from_raw_parts(b.mData.cast::<f32>(), b.mDataByteSize as usize / 4) }, b.mNumberChannels as usize))
    };
    let Some((left, wide)) = sound(0) else { return 0 };
    let mut heard = lock(&ear.heard);
    match sound(1) {
        Some((right, step)) if wide == 1 => heard.extend(left.iter().zip(right.iter().step_by(step)).map(|(l, r)| [*l, *r])),
        _ => heard.extend(left.chunks_exact(wide).map(|x| [x[0], x[wide.min(2) - 1]])),
    }
    drop(heard);
    ear.worker.unpark();
    0
}

struct Tap {
    tap: AudioObjectID,
    device: AudioObjectID,
    proc: AudioDeviceIOProcID,
    ear: Box<Ear>,
    rate: f64,
    of: Vec<AudioObjectID>,
}

impl Tap {
    fn open(of: Vec<AudioObjectID>, muted: bool) -> Result<Self> {
        let (create, _) = taps().context("this macOS has no audio taps")?;
        let numbers: Vec<_> = of.iter().map(|p| NSNumber::new_u32(*p)).collect();
        let name = "Rustify";
        let uid = unsafe {
            let about = CATapDescription::initStereoMixdownOfProcesses(CATapDescription::alloc(), &NSArray::from_retained_slice(&numbers));
            about.setPrivate(true);
            about.setName(&NSString::from_str(name));
            about.setMuteBehavior(if muted { CATapMuteBehavior::MutedWhenTapped } else { CATapMuteBehavior::Unmuted });
            about
        };
        let ear = Box::new(Ear { heard: Mutex::new(Vec::new()), worker: std::thread::current() });
        let mut this = Self { tap: NOTHING, device: NOTHING, proc: None, ear, rate: 0., of };
        worked("the tap", unsafe { create(&*uid, &mut this.tap) })?;
        let id = CFString::from_str(&unsafe { uid.UUID() }.UUIDString().to_string());
        let yes = CFNumber::new_i32(1);
        let part = dictionary(&[(kAudioSubTapUIDKey, id.as_ref()), (kAudioSubTapDriftCompensationKey, yes.as_ref())]);
        let parts = CFArray::from_retained_objects(&[part]);
        let own = CFString::from_str(&format!("com.rustify.desktop.{id}"));
        let whole = dictionary(&[
            (kAudioAggregateDeviceNameKey, CFString::from_str(name).as_ref()),
            (kAudioAggregateDeviceUIDKey, own.as_ref()),
            (kAudioAggregateDeviceIsPrivateKey, yes.as_ref()),
            (kAudioAggregateDeviceTapAutoStartKey, yes.as_ref()),
            (kAudioAggregateDeviceTapListKey, parts.as_ref()),
        ]);
        worked("the tap's device", unsafe { AudioHardwareCreateAggregateDevice(whole.as_opaque(), NonNull::from(&mut this.device)) })?;
        let since = Instant::now();
        while this.rate == 0. {
            ensure!(since.elapsed() < FORMAT_WAIT, "the tap's device has no sound format");
            this.rate = this.rate_now();
            std::thread::sleep(TURN);
        }
        let ear: *const Ear = &*this.ear;
        unsafe {
            worked("listening", AudioDeviceCreateIOProcID(this.device, Some(hear), ear.cast_mut().cast(), NonNull::from(&mut this.proc)))?;
            worked("starting the tap", AudioDeviceStart(this.device, this.proc))?;
        }
        Ok(this)
    }

    fn rate_now(&self) -> f64 {
        let streams = unsafe { list::<AudioObjectID>(self.device, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeInput) };
        let format = streams.first().map(|s| unsafe {
            list::<AudioStreamBasicDescription>(*s, kAudioStreamPropertyVirtualFormat, kAudioObjectPropertyScopeGlobal)
        });
        format.and_then(|f| f.first().map(|f| f.mSampleRate)).unwrap_or(0.)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        unsafe {
            if self.proc.is_some() {
                AudioDeviceStop(self.device, self.proc);
                AudioDeviceDestroyIOProcID(self.device, self.proc);
            }
            if self.device != NOTHING {
                AudioHardwareDestroyAggregateDevice(self.device);
            }
            if self.tap != NOTHING
                && let Some((_, destroy)) = taps()
            {
                destroy(self.tap);
            }
        }
    }
}

#[derive(Default)]
struct Line {
    ready: VecDeque<Frame>,
    playing: bool,
}

impl Line {
    fn add(&mut self, sound: &[Frame]) {
        self.ready.extend(sound);
        if self.ready.len() > TOO_LATE {
            self.ready.drain(..self.ready.len() - PRIME);
        }
    }

    fn fill(&mut self, out: &mut [Frame]) {
        let ready = self.ready.len();
        let playing = ready >= if self.playing { 1 } else { PRIME.max(out.len()) };
        out.fill_with(|| if playing { self.ready.pop_front().unwrap_or_default() } else { [0.; 2] });
        self.playing = playing && ready >= out.len();
    }
}

struct Speaker {
    unit: AudioUnit,
    line: Box<Mutex<Line>>,
    device: Option<AudioObjectID>,
}

unsafe extern "C-unwind" fn play(
    line: NonNull<c_void>,
    _: NonNull<AudioUnitRenderActionFlags>,
    _: NonNull<AudioTimeStamp>,
    _: u32,
    _: u32,
    out: *mut AudioBufferList,
) -> i32 {
    let (line, buffer) = unsafe { (line.cast::<Mutex<Line>>().as_ref(), &(*out).mBuffers[0]) };
    let out = unsafe { std::slice::from_raw_parts_mut(buffer.mData.cast::<Frame>(), buffer.mDataByteSize as usize / size_of::<Frame>()) };
    lock(line).fill(out);
    0
}

impl Speaker {
    fn open(device: Option<AudioObjectID>) -> Result<Self> {
        let about = AudioComponentDescription {
            componentType: kAudioUnitType_Output,
            componentSubType: if device.is_some() { kAudioUnitSubType_HALOutput } else { kAudioUnitSubType_DefaultOutput },
            componentManufacturer: kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        let format = AudioStreamBasicDescription {
            mSampleRate: RATE as f64,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: size_of::<Frame>() as u32,
            mFramesPerPacket: 1,
            mBytesPerFrame: size_of::<Frame>() as u32,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        let mut this = Self { unit: null_mut(), line: Box::default(), device };
        let line: *const Mutex<Line> = &*this.line;
        let callback = AURenderCallbackStruct { inputProc: Some(play), inputProcRefCon: line.cast_mut().cast() };
        unsafe {
            let found = AudioComponentFindNext(null_mut(), NonNull::from(&about));
            ensure!(!found.is_null(), "macOS has no output unit");
            worked("the output", AudioComponentInstanceNew(found, NonNull::from(&mut this.unit)))?;
            let set = |id, scope, data: *const c_void, size: usize| AudioUnitSetProperty(this.unit, id, scope, 0, data, size as u32);
            if let Some(d) = &device {
                worked("choosing the output", set(kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, (&raw const *d).cast(), size_of_val(d)))?;
            }
            worked("the output format", set(kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, (&raw const format).cast(), size_of_val(&format)))?;
            worked("the output feed", set(kAudioUnitProperty_SetRenderCallback, kAudioUnitScope_Input, (&raw const callback).cast(), size_of_val(&callback)))?;
            worked("preparing the output", AudioUnitInitialize(this.unit))?;
            worked("starting the output", AudioOutputUnitStart(this.unit))?;
        }
        Ok(this)
    }

    fn add(&self, sound: &[Frame]) {
        lock(&self.line).add(sound);
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        if !self.unit.is_null() {
            unsafe {
                AudioOutputUnitStop(self.unit);
                AudioUnitUninitialize(self.unit);
                AudioComponentInstanceDispose(self.unit);
            }
        }
    }
}

fn wanted(pid: u32) -> bool {
    SHARED.armed.load(Ordering::Relaxed) && SHARED.player.load(Ordering::Relaxed) == pid
}

fn listen(tap: &Tap, pid: u32, muted: bool, rack: &mut Rack, output: &Speaker, phones: &mut Option<Speaker>) {
    let mut resampler = Resampler::from(tap.rate);
    let (mut raw, mut sound) = (Vec::new(), Vec::new());
    let (mut loud, mut quiet) = (Vec::new(), Vec::new());
    let (mut last, mut looked) = (Instant::now(), None::<Instant>);
    let mut idle = false;
    while wanted(pid) {
        if looked.is_none_or(|t| t.elapsed() > LOOK) {
            looked = Some(Instant::now());
            if family(pid) != tap.of || tap.rate_now() != tap.rate {
                return;
            }
            let chosen = lock(&SHARED.phones).clone().and_then(|uid| devices().find(|(_, u)| *u == uid)).map(|(d, _)| d);
            if chosen != phones.as_ref().and_then(|p| p.device) {
                *phones = chosen.and_then(|d| Speaker::open(Some(d)).ok());
            }
        }
        std::thread::park_timeout(TURN);
        std::mem::swap(&mut raw, &mut *lock(&tap.ear.heard));
        if !raw.is_empty() {
            (last, idle) = (Instant::now(), false);
            if !muted && raw.iter().any(|x| *x != [0.; 2]) {
                ALLOWED.store(true, Ordering::Relaxed);
                return;
            }
            raw.drain(..).for_each(|x| resampler.push(x, &mut sound));
        } else if last.elapsed() > if idle { FILL } else { NO_SOUND } {
            sound.resize((last.elapsed().as_secs_f64() * RATE as f64) as usize, [0.; 2]);
            (last, idle) = (Instant::now(), true);
        } else {
            continue;
        }
        mixed(rack, sound.drain(..), 1., |y, p| {
            loud.push(y);
            quiet.extend(p);
        });
        *lock(&SHARED.bars) = rack.bars();
        if muted {
            output.add(&loud);
            if let Some(p) = phones {
                p.add(&quiet);
            }
        }
        loud.clear();
        quiet.clear();
    }
}

fn stream(pid: u32) -> Result<()> {
    let mut rack = Box::new(Rack::new());
    let output = Speaker::open(None)?;
    let mut phones = None;
    while wanted(pid) {
        let of = family(pid);
        if of.is_empty() {
            std::thread::park_timeout(LOOK);
            continue;
        }
        let muted = ALLOWED.load(Ordering::Relaxed);
        let tap = Tap::open(of, muted)?;
        SHARED.deaf.store(!muted, Ordering::Relaxed);
        listen(&tap, pid, muted, &mut rack, &output, &mut phones);
        SHARED.deaf.store(false, Ordering::Relaxed);
    }
    Ok(())
}

fn work() {
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) };
    loop {
        let pid = SHARED.player.load(Ordering::Relaxed);
        match (pid, SHARED.armed.load(Ordering::Relaxed)) {
            (_, false) => std::thread::park(),
            (0, true) => std::thread::park_timeout(LOOK),
            _ => {
                SHARED.running.store(true, Ordering::Release);
                let ended = stream(pid);
                lock(&SHARED.bars).fill(0.);
                SHARED.running.store(false, Ordering::Release);
                if ended.is_err() {
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        }
    }
}

pub fn start() -> Thread {
    std::thread::Builder::new().name("effects".into()).spawn(work).expect("effects thread").thread().clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_starts_only_with_enough_sound_and_starts_again_after_a_gap() {
        let mut line = Line::default();
        let mut out = [[1.; 2]; 100];
        line.add(&[[0.5; 2]; 100]);
        line.fill(&mut out);
        assert_eq!(out, [[0.; 2]; 100]);
        line.add(&vec![[0.5; 2]; PRIME]);
        line.fill(&mut out);
        assert_eq!(out, [[0.5; 2]; 100]);
        line.add(&vec![[0.25; 2]; TOO_LATE]);
        assert_eq!(line.ready.len(), PRIME);
        line.fill(&mut vec![[0.; 2]; PRIME + 1]);
        line.add(&[[0.5; 2]; 10]);
        line.fill(&mut out);
        assert_eq!(out, [[0.; 2]; 100]);
    }

    #[test]
    fn this_mac_has_taps_and_the_family_reaches_up_to_the_player() {
        assert!(available());
        let mut child = std::process::Command::new("/bin/sleep").arg("5").spawn().unwrap();
        assert_eq!(parent(child.id() as i32), std::process::id() as i32);
        assert!(family(child.id()).is_empty());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    #[ignore = "plays a system sound on the real speakers and needs the System Audio Recording permission"]
    fn another_program_is_heard_and_replaced() {
        let mut player = std::process::Command::new("/bin/sh").args(["-c", "while true; do afplay /System/Library/Sounds/Submarine.aiff; done"]).spawn().unwrap();
        super::super::player_started(Some(player.id()));
        super::super::arm(true);
        let since = Instant::now();
        let mut loudest = 0f32;
        while since.elapsed() < Duration::from_secs(8) && !(loudest > 0. && !super::super::deaf()) {
            loudest = super::super::bars().into_iter().fold(loudest, f32::max);
            std::thread::sleep(Duration::from_millis(20));
        }
        super::super::stop();
        player.kill().unwrap();
        player.wait().unwrap();
        assert!(ALLOWED.load(Ordering::Relaxed), "the tap stayed silent: is the permission given?");
        assert!(loudest > 0.);
    }

    #[test]
    fn every_output_has_an_id_and_a_name() {
        assert!(outputs().iter().all(|(id, name)| !id.is_empty() && !name.is_empty()));
    }
}
