//! Checked wrappers over the Core Audio calls the capture makes. Every `unsafe` block of the macOS
//! capture lives in this file, each with the reason it holds.

use super::convert::{Block, Pipe};
use super::model::{Identity, Plan, status_text};
use crate::capture::CaptureError;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_app_kit::NSRunningApplication;
use objc2_core_audio::{
    AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart,
    AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareDestroyAggregateDevice,
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, CATapDescription, kAudioAggregateDeviceIsPrivateKey,
    kAudioAggregateDeviceIsStackedKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePropertyDeviceIsAlive,
    kAudioDevicePropertyNominalSampleRate, kAudioHardwarePropertyProcessObjectList,
    kAudioHardwarePropertyTranslatePIDToProcessObject, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioProcessPropertyBundleID,
    kAudioProcessPropertyIsRunningOutput, kAudioProcessPropertyPID,
    kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey, kAudioTapPropertyFormat,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNumber, NSProcessInfo, NSString, NSUUID, ns_string,
};
use std::ffi::{CStr, c_void};
use std::mem::{MaybeUninit, size_of, transmute};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

pub type Object = AudioObjectID;

/// `kAudioHardwareBadPropertySizeError`, for a property that came back the wrong size.
const BAD_SIZE: i32 = 0x2173_697A;
/// `PROC_PIDPATHINFO_MAXSIZE`: the most `proc_pidpath` writes.
const PATH_MAX: usize = 4096;

unsafe extern "C" {
    /// libproc, part of libSystem: the path of a process's executable. Returns its length, or 0.
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

pub fn error(what: &str, status: i32) -> CaptureError {
    CaptureError::Backend(format!("{what}: {}", status_text(status)))
}

fn check(status: i32) -> Result<(), i32> {
    if status == 0 { Ok(()) } else { Err(status) }
}

fn address(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

const SYSTEM: Object = kAudioObjectSystemObject as Object;

/// Reads a fixed-size property, with an optional `i32` qualifier.
///
/// # Safety
/// Every bit pattern must be a valid `T`.
unsafe fn get<T: Copy>(object: Object, selector: u32, qualifier: Option<i32>) -> Result<T, i32> {
    let mut addr = address(selector);
    let mut size = size_of::<T>() as u32;
    let mut out = MaybeUninit::<T>::uninit();
    let (qualifier_size, qualifier_ptr) = match &qualifier {
        Some(q) => (size_of::<i32>() as u32, ptr::from_ref(q).cast::<c_void>()),
        None => (0, ptr::null()),
    };
    // SAFETY: `addr`, `size` and `out` are live locals sized for the call, and the qualifier
    // pointer is null or points at `qualifier`, which outlives it.
    check(unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut addr),
            qualifier_size,
            qualifier_ptr,
            NonNull::from(&mut size),
            NonNull::from(&mut out).cast::<c_void>(),
        )
    })?;
    if size as usize != size_of::<T>() {
        return Err(BAD_SIZE);
    }
    // SAFETY: the call wrote all `size_of::<T>()` bytes, and any bytes make a `T` by the caller's
    // promise.
    Ok(unsafe { out.assume_init() })
}

fn get_u32(object: Object, selector: u32, qualifier: Option<i32>) -> Result<u32, i32> {
    // SAFETY: every bit pattern is a `u32`.
    unsafe { get(object, selector, qualifier) }
}

/// The objects a property of the system object lists.
fn system_objects(selector: u32) -> Result<Vec<Object>, i32> {
    let mut addr = address(selector);
    let mut size = 0u32;
    // SAFETY: `addr` and `size` are live locals, and there is no qualifier.
    check(unsafe {
        AudioObjectGetPropertyDataSize(
            SYSTEM,
            NonNull::from(&mut addr),
            0,
            ptr::null(),
            NonNull::from(&mut size),
        )
    })?;
    // An object can appear between the two calls, so leave room for it.
    let mut objects = vec![0; size as usize / size_of::<Object>() + 16];
    let mut size = (objects.len() * size_of::<Object>()) as u32;
    // SAFETY: the buffer holds `size` bytes, and the call reports how many it filled in `size`.
    check(unsafe {
        AudioObjectGetPropertyData(
            SYSTEM,
            NonNull::from(&mut addr),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(objects.as_mut_slice()).cast::<c_void>(),
        )
    })?;
    objects.truncate(size as usize / size_of::<Object>());
    Ok(objects)
}

/// Every process object, including the ones that play nothing.
pub fn process_objects() -> Result<Vec<Object>, i32> {
    system_objects(kAudioHardwarePropertyProcessObjectList)
}

/// None when the process has gone since it was listed.
pub fn process_pid(object: Object) -> Option<u32> {
    // SAFETY: every bit pattern is an `i32`.
    let pid = unsafe { get::<i32>(object, kAudioProcessPropertyPID, None) }.ok()?;
    u32::try_from(pid).ok().filter(|&pid| pid > 0)
}

pub fn process_running_output(object: Object) -> bool {
    get_u32(object, kAudioProcessPropertyIsRunningOutput, None).is_ok_and(|v| v != 0)
}

/// A CFString property, which the HAL hands over retained.
fn get_string(object: Object, selector: u32) -> Option<String> {
    let mut addr = address(selector);
    let mut string: *mut NSString = ptr::null_mut();
    let mut size = size_of::<*mut NSString>() as u32;
    // SAFETY: `string` is a live pointer-sized out slot.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut addr),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut string).cast::<c_void>(),
        )
    };
    if status != 0 {
        return None;
    }
    // SAFETY: on success the HAL hands over a retained CFString, which is an NSString too (they
    // are toll-free bridged), and `Retained` takes over the release. A null gives `None`.
    let string = unsafe { Retained::from_raw(string) }?;
    Some(string.to_string()).filter(|s| !s.is_empty())
}

pub fn process_bundle_id(object: Object) -> Option<String> {
    get_string(object, kAudioProcessPropertyBundleID)
}

/// The device audio plays to, if there is one.
#[cfg(test)]
pub fn default_output() -> Option<Object> {
    get_u32(
        SYSTEM,
        objc2_core_audio::kAudioHardwarePropertyDefaultOutputDevice,
        None,
    )
    .ok()
    .filter(|&device| device != 0)
}

/// The channel count of each input buffer an IO proc on `device` receives.
#[cfg(test)]
pub fn input_channels(device: Object) -> Result<Vec<u32>, i32> {
    let mut addr = AudioObjectPropertyAddress {
        mSelector: objc2_core_audio::kAudioDevicePropertyStreamConfiguration,
        mScope: objc2_core_audio::kAudioObjectPropertyScopeInput,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut size = 0u32;
    // SAFETY: `addr` and `size` are live locals, and there is no qualifier.
    check(unsafe {
        AudioObjectGetPropertyDataSize(
            device,
            NonNull::from(&mut addr),
            0,
            ptr::null(),
            NonNull::from(&mut size),
        )
    })?;
    // Whole `u64` words, so the buffer list's pointers are aligned.
    let mut words = vec![0u64; (size as usize).div_ceil(size_of::<u64>())];
    // SAFETY: `words` holds at least `size` bytes, and the call reports how many it filled.
    check(unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&mut addr),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(words.as_mut_slice()).cast::<c_void>(),
        )
    })?;
    let list = words.as_ptr().cast::<AudioBufferList>();
    let header = std::mem::offset_of!(AudioBufferList, mBuffers);
    if (size as usize) < header {
        return Err(BAD_SIZE);
    }
    // SAFETY: the call filled the header, and `words` is aligned for it.
    let count = unsafe { (*list).mNumberBuffers } as usize;
    if header + count * size_of::<AudioBuffer>() > size as usize {
        return Err(BAD_SIZE);
    }
    // SAFETY: the call filled `count` buffers after the header, as checked above.
    let first = unsafe { (&raw const (*list).mBuffers).cast::<AudioBuffer>() };
    Ok((0..count)
        // SAFETY: `i < count`.
        .map(|i| unsafe { (*first.add(i)).mNumberChannels })
        .collect())
}

/// The process object of `pid`, if that process has talked to Core Audio yet.
pub fn translate_pid(pid: u32) -> Option<Object> {
    let pid = i32::try_from(pid).ok()?;
    get_u32(
        SYSTEM,
        kAudioHardwarePropertyTranslatePIDToProcessObject,
        Some(pid),
    )
    .ok()
    .filter(|&object| object != 0)
}

/// The executable path and the app's localized name, as far as the OS will say.
pub fn identity(pid: u32) -> Identity {
    let Ok(raw) = i32::try_from(pid) else {
        return Identity::default();
    };
    let mut buffer = [0u8; PATH_MAX];
    // SAFETY: the buffer holds `PATH_MAX` bytes, the size passed, and libproc writes at most that.
    let len = unsafe { proc_pidpath(raw, buffer.as_mut_ptr().cast(), PATH_MAX as u32) };
    let exe_path = usize::try_from(len)
        .ok()
        .filter(|&len| len > 0)
        .and_then(|len| buffer.get(..len))
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
    // An app has no running-application record while it starts or quits, or when it is no app.
    let localized_name = NSRunningApplication::runningApplicationWithProcessIdentifier(raw)
        .and_then(|app| app.localizedName())
        .map(|name| name.to_string());
    Identity {
        exe_path,
        localized_name,
    }
}

/// Runs `f` in an autorelease pool, so a thread of ours that has none does not leak what Cocoa
/// autoreleases for it.
pub fn pooled<T>(f: impl FnOnce() -> T) -> T {
    autoreleasepool(|_| f())
}

/// The macOS version as `(major, minor)`.
pub fn os_version() -> (isize, isize) {
    let v = NSProcessInfo::processInfo().operatingSystemVersion();
    (v.majorVersion, v.minorVersion)
}

type CreateTap = unsafe extern "C-unwind" fn(Option<&CATapDescription>, *mut Object) -> i32;
type DestroyTap = unsafe extern "C-unwind" fn(Object) -> i32;

/// The two Core Audio calls that arrived in macOS 14.2. This module looks them up by name when
/// first needed instead of linking them, so a missing symbol gives `Unsupported`, not a crash.
/// cpal, which plays the room, still calls `AudioHardwareDestroyProcessTap` in a destructor, so the
/// binary imports that symbol (`nm -um` on macOS CI). It is bound lazily and only called for cpal's
/// loopback input, which AudioMosh never opens.
struct TapApi {
    create: CreateTap,
    destroy: DestroyTap,
}

fn tap_api() -> Result<&'static TapApi, CaptureError> {
    static API: OnceLock<Option<TapApi>> = OnceLock::new();
    API.get_or_init(|| {
        let find = |name: &CStr| {
            // SAFETY: `dlsym` reads the NUL-terminated name and searches the images already
            // loaded, CoreAudio among them. A name it lacks gives null.
            NonNull::new(unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) })
        };
        let create = find(c"AudioHardwareCreateProcessTap")?;
        let destroy = find(c"AudioHardwareDestroyProcessTap")?;
        // `CATapDescription` is looked up by name too: objc2 resolves a class when it is first
        // used, and panics if the system lacks it.
        AnyClass::get(c"CATapDescription")?;
        // SAFETY: macOS 14.2 and later export these names with exactly these C signatures.
        Some(unsafe {
            TapApi {
                create: transmute::<*mut c_void, CreateTap>(create.as_ptr()),
                destroy: transmute::<*mut c_void, DestroyTap>(destroy.as_ptr()),
            }
        })
    })
    .as_ref()
    .ok_or(CaptureError::Unsupported)
}

/// Whether this macOS has the process tap calls.
pub fn tap_supported() -> bool {
    tap_api().is_ok()
}

pub struct Tap {
    pub id: Object,
    api: &'static TapApi,
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: `id` came from `api.create` and is destroyed only here. A failure leaves
        // nothing to do, so the status is dropped.
        let _ = unsafe { (self.api.destroy)(self.id) };
    }
}

/// A stereo mixdown of `plan`'s processes, or of all the others. Also returns the tap's UID.
pub fn create_tap(plan: &Plan) -> Result<(Tap, Retained<NSString>), CaptureError> {
    let api = tap_api()?;
    pooled(|| {
        let numbers: Vec<_> = plan.objects.iter().map(|&o| NSNumber::new_u32(o)).collect();
        let list = NSArray::from_retained_slice(&numbers);
        let this = CATapDescription::alloc();
        // SAFETY: `list` holds NSNumbers of process object ids, as the initializers document.
        let desc = unsafe {
            if plan.exclude {
                CATapDescription::initStereoGlobalTapButExcludeProcesses(this, &list)
            } else {
                CATapDescription::initStereoMixdownOfProcesses(this, &list)
            }
        };
        // SAFETY: plain setters and a getter on a description we own. The tap stays unmuted, so
        // the apps keep playing, and private, so no other process sees it.
        let uuid = unsafe {
            desc.setName(ns_string!("AudioMosh"));
            desc.setPrivate(true);
            desc.UUID().UUIDString()
        };
        let mut id: Object = 0;
        // SAFETY: `desc` is a valid description and `id` a live out slot.
        check(unsafe { (api.create)(Some(&desc), &mut id) })
            .map_err(|s| error("creating the process tap", s))?;
        Ok((Tap { id, api }, uuid))
    })
}

/// The tap's sample rate. Fails unless it is 32-bit float, which is all the callback reads.
pub fn tap_rate(tap: &Tap) -> Result<f64, CaptureError> {
    // SAFETY: a stream description is plain numbers, so every bit pattern is valid.
    let format =
        unsafe { get::<AudioStreamBasicDescription>(tap.id, kAudioTapPropertyFormat, None) }
            .map_err(|s| error("reading the tap format", s))?;
    super::model::tap_rate(
        format.mSampleRate,
        format.mFormatFlags & objc2_core_audio_types::kAudioFormatFlagIsFloat != 0,
        format.mBitsPerChannel,
    )
}

pub struct Aggregate {
    pub id: Object,
}

impl Drop for Aggregate {
    fn drop(&mut self) {
        // SAFETY: `id` came from `AudioHardwareCreateAggregateDevice` and is destroyed only here.
        let _ = unsafe { AudioHardwareDestroyAggregateDevice(self.id) };
    }
}

fn key(name: &CStr) -> Retained<NSString> {
    NSString::from_str(&name.to_string_lossy())
}

/// A private device whose only member is the tap. It starts the tap when IO starts. It has no
/// sub-device: a real device there would add its own input streams, a headset's microphone or
/// BlackHole's loopback, to the IO proc's input next to the tap.
fn create_aggregate(tap_uid: &NSString) -> Result<Aggregate, CaptureError> {
    pooled(|| {
        let yes = NSNumber::new_bool(true);
        let no = NSNumber::new_bool(false);
        let sub_tap = NSDictionary::<NSString, AnyObject>::from_slices(
            &[
                &*key(kAudioSubTapUIDKey),
                &*key(kAudioSubTapDriftCompensationKey),
            ],
            &[tap_uid, &*yes],
        );
        let taps = NSArray::from_retained_slice(&[sub_tap]);
        let uid = NSUUID::new().UUIDString();
        let name = ns_string!("AudioMosh capture");
        let description = NSDictionary::<NSString, AnyObject>::from_slices(
            &[
                &*key(kAudioAggregateDeviceNameKey),
                &*key(kAudioAggregateDeviceUIDKey),
                &*key(kAudioAggregateDeviceIsPrivateKey),
                &*key(kAudioAggregateDeviceIsStackedKey),
                &*key(kAudioAggregateDeviceTapAutoStartKey),
                &*key(kAudioAggregateDeviceTapListKey),
            ],
            &[name, &*uid, &*yes, &*no, &*yes, &*taps],
        );
        let mut id: Object = 0;
        // SAFETY: an NSDictionary is a CFDictionary (toll-free bridged) and stays alive through the
        // call, and `id` is a live out slot.
        let status = unsafe {
            AudioHardwareCreateAggregateDevice(
                &*Retained::as_ptr(&description).cast(),
                NonNull::from(&mut id),
            )
        };
        if status != 0 {
            return Err(error("creating the aggregate device", status));
        }
        Ok(Aggregate { id })
    })
}

impl Aggregate {
    /// The rate its IO cycles run at.
    pub fn rate(&self) -> Option<f64> {
        // SAFETY: every bit pattern is an `f64`.
        unsafe { get(self.id, kAudioDevicePropertyNominalSampleRate, None) }.ok()
    }
}

/// A tap, the aggregate device that reads it, and the rate that device delivers.
pub fn open_tap(plan: &Plan) -> Result<(Tap, Aggregate, f64), CaptureError> {
    let (tap, tap_uid) = create_tap(plan)?;
    let tap_rate = tap_rate(&tap)?;
    let aggregate = create_aggregate(&tap_uid)?;
    let rate = aggregate.rate().unwrap_or(tap_rate);
    Ok((tap, aggregate, rate))
}

/// What the IO callback works on. It lives on the heap, so its address stays put.
pub struct IoState {
    pub pipe: Pipe,
    /// False once the callback has panicked. It stops writing then, and the capture reads as stopped.
    pub alive: Arc<AtomicBool>,
}

/// Owns an `IoState` that the IO callback reaches through a raw pointer.
pub struct State {
    io: NonNull<IoState>,
    /// Set when an IO proc on this state could not be stopped or removed. Core Audio may still
    /// call it, so the state is leaked instead of freed.
    stuck: Arc<AtomicBool>,
}

// SAFETY: it owns an `IoState`, which is `Send`, and only the IO callback shares it, never while
// the owner frees it.
unsafe impl Send for State {}

impl State {
    pub fn new(state: IoState) -> Self {
        Self {
            io: NonNull::from(Box::leak(Box::new(state))),
            stuck: Arc::default(),
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if self.stuck.load(Ordering::Relaxed) {
            return;
        }
        // SAFETY: made by `Box::leak` in `new` and freed only here. `Handle` drops the `Running`
        // that holds the callback first, and the `Io` in it sets `stuck` unless Core Audio
        // confirmed that the callback is gone.
        drop(unsafe { Box::from_raw(self.io.as_ptr()) });
    }
}

/// The input of one IO cycle, if it holds samples.
///
/// # Safety
/// `list` must point at a valid `AudioBufferList` that stays unchanged for `'a`.
unsafe fn block<'a>(list: NonNull<AudioBufferList>) -> Option<Block<'a>> {
    let list = list.as_ptr();
    // SAFETY: the caller promises a valid list.
    let count = unsafe { (*list).mNumberBuffers } as usize;
    // The buffers follow the header in memory; `mBuffers` only names the first.
    // SAFETY: as above, and `&raw` takes the address without making a reference to one element.
    let first = unsafe { (&raw const (*list).mBuffers).cast::<AudioBuffer>() };
    let buffer = |i: usize| -> Option<(&'a [f32], usize)> {
        // SAFETY: `i < count`, so the list holds this buffer.
        let b = unsafe { &*first.add(i) };
        let data = b.mData.cast::<f32>();
        let len = b.mDataByteSize as usize / size_of::<f32>();
        // A disabled stream has no data.
        if data.is_null() || !data.is_aligned() || len == 0 {
            return None;
        }
        // SAFETY: Core Audio promises `mDataByteSize` bytes at `mData` for this cycle.
        Some((
            unsafe { std::slice::from_raw_parts(data, len) },
            b.mNumberChannels as usize,
        ))
    };
    match count {
        0 => None,
        1 => buffer(0).map(|(data, channels)| Block::Interleaved { data, channels }),
        _ => {
            let (left, _) = buffer(0)?;
            Some(Block::Planar {
                left,
                right: buffer(1).map(|(right, _)| right),
            })
        }
    }
}

/// Real-time: no locks, no allocation. A panic must not unwind into Core Audio.
unsafe extern "C-unwind" fn io_proc(
    _device: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _input_time: NonNull<AudioTimeStamp>,
    _output: NonNull<AudioBufferList>,
    _output_time: NonNull<AudioTimeStamp>,
    client: *mut c_void,
) -> i32 {
    // SAFETY: `client` is the `IoState` registered with this proc. Core Audio runs the proc on one
    // thread at a time, and `State` outlives the registration.
    let state = unsafe { &mut *client.cast::<IoState>() };
    if !state.alive.load(Ordering::Relaxed) {
        return 0;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Core Audio passes a valid list that holds for this call.
        if let Some(block) = unsafe { block(input) } {
            state.pipe.push(block);
        }
    }));
    if outcome.is_err() {
        state.alive.store(false, Ordering::Relaxed);
    }
    0
}

/// The error of a step that needs the audio capture permission, with what the user can do.
fn refused(what: &str, status: i32) -> CaptureError {
    CaptureError::Backend(format!(
        "{what}: {}. If macOS refused to let this app record audio, turn it on in System \
         Settings > Privacy & Security > Screen & System Audio Recording, then share again",
        status_text(status)
    ))
}

/// An IO proc on a device. Dropping it stops the proc and removes it.
pub struct Io {
    device: Object,
    proc_id: AudioDeviceIOProcID,
    stuck: Arc<AtomicBool>,
}

impl Io {
    pub fn new(device: Object, state: &State) -> Result<Self, CaptureError> {
        // Two procs on one state would both write through it.
        if state.stuck.load(Ordering::Relaxed) {
            return Err(CaptureError::Backend(
                "an earlier IO proc could not be stopped".into(),
            ));
        }
        let mut proc_id: AudioDeviceIOProcID = None;
        // SAFETY: `io_proc` matches the IO proc signature, the state pointer stays valid until
        // `Drop` has removed the proc, and `proc_id` is a live out slot.
        let status = unsafe {
            AudioDeviceCreateIOProcID(
                device,
                Some(io_proc),
                state.io.as_ptr().cast::<c_void>(),
                NonNull::from(&mut proc_id),
            )
        };
        check(status).map_err(|s| refused("creating the IO proc", s))?;
        Ok(Io {
            device,
            proc_id,
            stuck: state.stuck.clone(),
        })
    }

    /// Starts IO. macOS can hold this call while it asks the user for audio capture permission.
    pub fn run(&self) -> Result<(), CaptureError> {
        // SAFETY: `proc_id` is the proc created on `device`.
        check(unsafe { AudioDeviceStart(self.device, self.proc_id) })
            .map_err(|s| refused("starting the aggregate device", s))
    }
}

impl Drop for Io {
    fn drop(&mut self) {
        // SAFETY: `proc_id` belongs to `device`. Stopping returns once IO is off, and destroying
        // the proc returns once no cycle still runs it.
        let (stopped, removed) = unsafe {
            (
                AudioDeviceStop(self.device, self.proc_id),
                AudioDeviceDestroyIOProcID(self.device, self.proc_id),
            )
        };
        // Without both, the callback may still run, so its state must outlive it.
        if stopped != 0 || removed != 0 {
            self.stuck.store(true, Ordering::Relaxed);
        }
    }
}

/// A tap read through its own aggregate device. Fields drop in this order: the IO proc goes first,
/// the tap last.
pub struct Running {
    _io: Io,
    aggregate: Aggregate,
    _tap: Tap,
}

impl Running {
    pub fn start(tap: Tap, aggregate: Aggregate, state: &State) -> Result<Self, CaptureError> {
        let io = Io::new(aggregate.id, state)?;
        io.run()?;
        Ok(Self {
            _io: io,
            aggregate,
            _tap: tap,
        })
    }

    /// False once the device has gone away or runs at a rate other than `rate`, the one the pipe
    /// was built for. Samples at another rate would play at the wrong pitch and speed.
    pub fn delivers_at(&self, rate: f64) -> bool {
        get_u32(self.aggregate.id, kAudioDevicePropertyDeviceIsAlive, None).is_ok_and(|v| v != 0)
            && self.aggregate.rate().is_none_or(|now| now == rate)
    }
}
