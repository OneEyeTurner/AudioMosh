//! Checked wrappers over the Core Audio calls the capture makes. Every `unsafe` block of the macOS
//! capture lives in this file, each with the reason it holds.

use super::model::{Block, Identity, Plan, status_text};
use crate::capture::CaptureError;
use crate::capture::convert::Convert;
use crate::capture::macos_shared::Switch;
use crate::silencing::tap::Uids;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_app_kit::NSRunningApplication;
use objc2_core_audio::{
    AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart,
    AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareDestroyAggregateDevice,
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, AudioObjectSetPropertyData, CATapDescription, CATapMuteBehavior,
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceIsStackedKey,
    kAudioAggregateDeviceNameKey, kAudioAggregateDeviceTapAutoStartKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey,
    kAudioDevicePropertyDeviceIsAlive, kAudioDevicePropertyNominalSampleRate,
    kAudioDevicePropertyTransportType, kAudioHardwareBadPropertySizeError,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyProcessObjectList,
    kAudioHardwarePropertyTranslatePIDToProcessObject, kAudioHardwarePropertyTranslateUIDToDevice,
    kAudioHardwarePropertyTranslateUIDToTap, kAudioHardwareUnspecifiedError,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
    kAudioProcessPropertyBundleID, kAudioProcessPropertyIsRunningOutput, kAudioProcessPropertyPID,
    kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey, kAudioTapPropertyDescription,
    kAudioTapPropertyFormat,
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
        return Err(kAudioHardwareBadPropertySizeError);
    }
    // SAFETY: the call wrote all `size_of::<T>()` bytes, and any bytes make a `T` by the caller's
    // promise.
    Ok(unsafe { out.assume_init() })
}

fn get_u32(object: Object, selector: u32, qualifier: Option<i32>) -> Result<u32, i32> {
    // SAFETY: every bit pattern is a `u32`.
    unsafe { get(object, selector, qualifier) }
}

pub fn process_objects() -> Result<Vec<Object>, i32> {
    let mut addr = address(kAudioHardwarePropertyProcessObjectList);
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

pub fn process_pid(object: Object) -> Option<u32> {
    // SAFETY: every bit pattern is an `i32`.
    let pid = unsafe { get::<i32>(object, kAudioProcessPropertyPID, None) }.ok()?;
    u32::try_from(pid).ok().filter(|&pid| pid > 0)
}

pub fn process_running_output(object: Object) -> bool {
    get_u32(object, kAudioProcessPropertyIsRunningOutput, None).is_ok_and(|v| v != 0)
}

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
        return Err(kAudioHardwareBadPropertySizeError);
    }
    // SAFETY: the call filled the header, and `words` is aligned for it.
    let count = unsafe { (*list).mNumberBuffers } as usize;
    if header + count * size_of::<AudioBuffer>() > size as usize {
        return Err(kAudioHardwareBadPropertySizeError);
    }
    // SAFETY: the call filled `count` buffers after the header, as checked above.
    let first = unsafe { (&raw const (*list).mBuffers).cast::<AudioBuffer>() };
    Ok((0..count)
        // SAFETY: `i < count`.
        .map(|i| unsafe { (*first.add(i)).mNumberChannels })
        .collect())
}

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

pub fn identity(pid: u32) -> Identity {
    let Ok(raw) = i32::try_from(pid) else {
        return Identity::default();
    };
    let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer holds the size passed, and libproc writes at most that.
    let len = unsafe { libc::proc_pidpath(raw, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    let exe_path = usize::try_from(len)
        .ok()
        .filter(|&len| len > 0)
        .and_then(|len| buffer.get(..len))
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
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

pub fn os_version() -> (isize, isize) {
    let v = NSProcessInfo::processInfo().operatingSystemVersion();
    (v.majorVersion, v.minorVersion)
}

/// The version and the build, as macOS words them.
pub fn os_text() -> String {
    pooled(|| {
        NSProcessInfo::processInfo()
            .operatingSystemVersionString()
            .to_string()
    })
}

/// The transport type and the sample rate of the default output device. Never its name, which can
/// hold the user's.
pub fn default_output() -> Option<(u32, f64)> {
    let device = get_u32(SYSTEM, kAudioHardwarePropertyDefaultOutputDevice, None).ok()?;
    let transport = get_u32(device, kAudioDevicePropertyTransportType, None).ok()?;
    // SAFETY: every bit pattern is an `f64`.
    let rate = unsafe { get(device, kAudioDevicePropertyNominalSampleRate, None) }.ok()?;
    Some((transport, rate))
}

/// Ends this process with the signal of `kill -9`. Nothing of ours runs after it: no destructor, no
/// `atexit`, no signal handler.
pub fn kill_self() -> ! {
    // SAFETY: both calls take and return plain numbers.
    unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    // Not reached: a process cannot block SIGKILL.
    std::process::abort()
}

/// Ends this process at once with a code of success and runs no `atexit` handler.
pub fn exit_now() -> ! {
    // SAFETY: it takes a plain number and never returns.
    unsafe { libc::_exit(0) }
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

pub fn tap_supported() -> bool {
    tap_api().is_ok()
}

/// The object that the system object names by `uid`, if it shows this process one.
fn object_named(selector: u32, uid: &str) -> Option<Object> {
    pooled(|| {
        let mut addr = address(selector);
        let uid = NSString::from_str(uid);
        let qualifier = Retained::as_ptr(&uid);
        let mut object: Object = 0;
        let mut size = size_of::<Object>() as u32;
        // SAFETY: the qualifier is a pointer to a CFString, which an NSString is too (toll-free
        // bridged), and `uid` keeps it alive through the call. The rest are live locals sized for
        // the call.
        check(unsafe {
            AudioObjectGetPropertyData(
                SYSTEM,
                NonNull::from(&mut addr),
                size_of::<*const NSString>() as u32,
                ptr::from_ref(&qualifier).cast::<c_void>(),
                NonNull::from(&mut size),
                NonNull::from(&mut object).cast::<c_void>(),
            )
        })
        .ok()?;
        (object != 0).then_some(object)
    })
}

pub fn tap_named(uid: &str) -> Option<Object> {
    object_named(kAudioHardwarePropertyTranslateUIDToTap, uid)
}

fn device_named(uid: &str) -> Option<Object> {
    object_named(kAudioHardwarePropertyTranslateUIDToDevice, uid)
}

/// Whether macOS still names the tap or the aggregate device of `uids`.
pub fn any_named(uids: &Uids) -> bool {
    tap_named(&uids.tap).is_some() || device_named(&uids.device).is_some()
}

/// Destroys the tap and the aggregate device that `uids` name, the device first, and says what it
/// found. Only for objects that no `TapDevice` of this process owns.
pub fn remove_named(uids: &Uids) -> String {
    let said = |found: Option<i32>| match found {
        None => "gone".to_owned(),
        Some(0) => "was still there and is removed".to_owned(),
        Some(status) => format!("is still there: {}", status_text(status)),
    };
    let device = device_named(&uids.device).map(|id| {
        // SAFETY: the system object just named this device, and no owner here destroys it.
        unsafe { AudioHardwareDestroyAggregateDevice(id) }
    });
    let tap = tap_api().ok().and_then(|api| {
        // SAFETY: as above, for the tap.
        tap_named(&uids.tap).map(|id| unsafe { (api.destroy)(id) })
    });
    format!("tap {}, its device {}", said(tap), said(device))
}

pub struct Tap {
    api: &'static TapApi,
    control: TapControl,
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: the id came from `api.create` and is destroyed only here.
        let _ = unsafe { (self.api.destroy)(self.control.id) };
    }
}

impl Tap {
    pub fn control(&self) -> TapControl {
        self.control.clone()
    }
}

/// What it takes to describe a live tap again, so another thread can change its mute behavior.
/// A call on a tap that is gone is an error, or reaches another tap that got the id. So
/// `macos_shared::Tap` never switches a tap that has ended.
#[derive(Clone)]
pub struct TapControl {
    id: Object,
    plan: Plan,
    uuid: Retained<NSUUID>,
}

impl Switch for TapControl {
    fn id(&self) -> Object {
        self.id
    }

    /// `MutedWhenTapped` keeps the tapped processes off the speakers while AudioMosh reads the
    /// tap, and still hands their audio to the tap. The mute ends with the tap. Whether a crash
    /// ends it too is unproven: `silencing::tap::crash` tests it. The description is built again
    /// rather than read back: the HAL does not say who releases the one it hands out.
    ///
    /// `AudioHardware.h` says a live tap can be changed so, and it needs the audio capture
    /// permission. With that unanswered on a CI runner the call blocked for a minute and
    /// Core Audio answered no process for the rest of the run, so this can block for long.
    fn set_muted(&self, muted: bool) -> Result<(), String> {
        pooled(|| {
            let desc = describe(&self.plan, &self.uuid, muted);
            let addr = address(kAudioTapPropertyDescription);
            let value = Retained::as_ptr(&desc);
            // SAFETY: `addr` and `value` are live locals, and `value` points at a description
            // that `desc` keeps alive through the call. The id is plain data, and the HAL refuses
            // one it does not know.
            check(unsafe {
                AudioObjectSetPropertyData(
                    self.id,
                    NonNull::from(&addr),
                    0,
                    ptr::null(),
                    size_of::<*const CATapDescription>() as u32,
                    NonNull::from(&value).cast::<c_void>(),
                )
            })
            .map_err(status_text)
        })
    }
}

impl TapControl {
    /// The mute behavior in the description the HAL holds for the tap, as `CATapMuteBehavior`
    /// numbers it. For a diagnostic: each read may leak one small description.
    pub fn mute_behavior(&self) -> Result<isize, i32> {
        pooled(|| {
            let mut addr = address(kAudioTapPropertyDescription);
            let mut desc: *mut AnyObject = ptr::null_mut();
            let mut size = size_of::<*mut AnyObject>() as u32;
            // SAFETY: `desc` is a live pointer-sized out slot, and the rest are live locals. The id
            // is as in `set_muted`.
            check(unsafe {
                AudioObjectGetPropertyData(
                    self.id,
                    NonNull::from(&mut addr),
                    0,
                    ptr::null(),
                    NonNull::from(&mut size),
                    NonNull::from(&mut desc).cast::<c_void>(),
                )
            })?;
            // SAFETY: on success the slot holds null or a live object. The HAL does not say who
            // releases it, so this takes a retain of its own and releases only that one.
            let desc = unsafe { Retained::retain(desc) }.ok_or(kAudioHardwareUnspecifiedError)?;
            let desc = desc
                .downcast::<CATapDescription>()
                .map_err(|_| kAudioHardwareUnspecifiedError)?;
            // SAFETY: a plain getter.
            Ok(unsafe { desc.isMuted() }.0)
        })
    }
}

/// The description of the tap `plan` asks for, named by `uuid`: the aggregate device finds its
/// tap by that.
fn describe(plan: &Plan, uuid: &NSUUID, muted: bool) -> Retained<CATapDescription> {
    let (Plan::Only(objects) | Plan::AllBut(objects)) = plan;
    let numbers: Vec<_> = objects.iter().map(|&o| NSNumber::new_u32(o)).collect();
    let list = NSArray::from_retained_slice(&numbers);
    let this = CATapDescription::alloc();
    // SAFETY: `list` holds NSNumbers of process object ids, as the initializers document.
    let desc = unsafe {
        match plan {
            Plan::Only(_) => CATapDescription::initStereoMixdownOfProcesses(this, &list),
            Plan::AllBut(_) => {
                CATapDescription::initStereoGlobalTapButExcludeProcesses(this, &list)
            }
        }
    };
    let behavior = if muted {
        CATapMuteBehavior::MutedWhenTapped
    } else {
        CATapMuteBehavior::Unmuted
    };
    // SAFETY: plain setters on a description we own.
    unsafe {
        desc.setName(ns_string!("AudioMosh"));
        desc.setPrivate(true);
        desc.setUUID(uuid);
        desc.setMuteBehavior(behavior);
    }
    desc
}

/// Names for a tap and its aggregate device that nothing else has. It makes no call to Core Audio.
pub fn new_uids() -> Uids {
    let new = || NSUUID::new().UUIDString().to_string();
    Uids {
        tap: new(),
        device: new(),
    }
}

fn create_tap(plan: &Plan, uid: &str, muted: bool) -> Result<Tap, CaptureError> {
    let api = tap_api()?;
    pooled(|| {
        let uuid = NSUUID::from_string(&NSString::from_str(uid))
            .ok_or_else(|| CaptureError::Backend(format!("{uid} is no name for a tap")))?;
        let desc = describe(plan, &uuid, muted);
        let mut id: Object = 0;
        // SAFETY: `desc` is a valid description and `id` a live out slot.
        check(unsafe { (api.create)(Some(&desc), &mut id) })
            .map_err(|s| error("creating the process tap", s))?;
        Ok(Tap {
            api,
            control: TapControl {
                id,
                plan: plan.clone(),
                uuid,
            },
        })
    })
}

fn tap_rate(tap: &Tap) -> Result<f64, CaptureError> {
    // SAFETY: a stream description is plain numbers, so every bit pattern is valid.
    let format = unsafe {
        get::<AudioStreamBasicDescription>(tap.control.id, kAudioTapPropertyFormat, None)
    }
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

/// No sub-device: a real device there would add its own input streams, a headset's microphone or
/// BlackHole's loopback, to the IO proc's input next to the tap.
fn create_aggregate(uids: &Uids) -> Result<Aggregate, CaptureError> {
    pooled(|| {
        let tap_uid = NSString::from_str(&uids.tap);
        let yes = NSNumber::new_bool(true);
        let no = NSNumber::new_bool(false);
        let sub_tap = NSDictionary::<NSString, AnyObject>::from_slices(
            &[
                &*key(kAudioSubTapUIDKey),
                &*key(kAudioSubTapDriftCompensationKey),
            ],
            &[&*tap_uid, &*yes],
        );
        let taps = NSArray::from_retained_slice(&[sub_tap]);
        let uid = NSString::from_str(&uids.device);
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

/// Fields drop in declaration order: the aggregate device before the tap it reads.
pub struct TapDevice {
    pub aggregate: Aggregate,
    tap: Tap,
    pub nominal_rate: f64,
    uids: Uids,
}

impl TapDevice {
    pub fn uids(&self) -> Uids {
        self.uids.clone()
    }

    #[cfg(test)]
    pub fn tap(&self) -> TapControl {
        self.tap.control()
    }
}

/// Creates a tap and the aggregate device that reads it, with these names. A tap created `muted`
/// mutes its processes from the moment something reads it.
pub fn open_tap(plan: &Plan, uids: &Uids, muted: bool) -> Result<TapDevice, CaptureError> {
    let tap = create_tap(plan, &uids.tap, muted)?;
    let tap_rate = tap_rate(&tap)?;
    let aggregate = create_aggregate(uids)?;
    let nominal_rate = nominal_rate(aggregate.id).unwrap_or(tap_rate);
    Ok(TapDevice {
        aggregate,
        tap,
        nominal_rate,
        uids: uids.clone(),
    })
}

pub struct IoState {
    pub convert: Convert,
    pub panicked: Arc<AtomicBool>,
    /// Set at the first sample that is not zero.
    pub heard: Arc<AtomicBool>,
}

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
    if state.panicked.load(Ordering::Relaxed) {
        return 0;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Core Audio passes a valid list that holds for this call.
        if let Some(block) = unsafe { block(input) } {
            if !state.heard.load(Ordering::Relaxed) && block.has_sound() {
                state.heard.store(true, Ordering::Relaxed);
            }
            block.push_into(&mut state.convert);
        }
    }));
    if outcome.is_err() {
        state.panicked.store(true, Ordering::Relaxed);
    }
    0
}

/// IO is where a refused audio recording permission would surface, so its errors say how to allow
/// it.
fn io_error(what: &str, status: i32) -> CaptureError {
    CaptureError::Backend(format!(
        "{what}: {}. If macOS refused to let this app record audio, turn it on in System \
         Settings > Privacy & Security > Screen & System Audio Recording, then share again",
        status_text(status)
    ))
}

struct Io {
    device: Object,
    proc_id: AudioDeviceIOProcID,
    stuck: Arc<AtomicBool>,
}

impl Io {
    fn new(device: Object, state: &State) -> Result<Self, CaptureError> {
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
        check(status).map_err(|s| io_error("creating the IO proc", s))?;
        Ok(Io {
            device,
            proc_id,
            stuck: state.stuck.clone(),
        })
    }

    /// macOS can hold this call while it asks the user for audio capture permission.
    fn run(&self) -> Result<(), CaptureError> {
        // SAFETY: `proc_id` is the proc created on `device`.
        check(unsafe { AudioDeviceStart(self.device, self.proc_id) })
            .map_err(|s| io_error("starting the aggregate device", s))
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

/// Fields drop in declaration order: the IO proc first, then the aggregate device, then the tap.
pub struct Running {
    _io: Io,
    device: TapDevice,
}

impl Running {
    pub fn start(device: TapDevice, state: &State) -> Result<Self, CaptureError> {
        let io = Io::new(device.aggregate.id, state)?;
        io.run()?;
        Ok(Self { _io: io, device })
    }

    pub fn tap(&self) -> TapControl {
        self.device.tap.control()
    }

    pub fn uids(&self) -> Uids {
        self.device.uids()
    }

    /// For [`delivers_at`].
    pub fn device(&self) -> Object {
        self.device.aggregate.id
    }
}

/// Whether the aggregate `device` runs at `rate`, the one the converter was built for: audio at
/// another rate would play at the wrong pitch. False for a device that is gone.
pub fn delivers_at(device: Object, rate: f64) -> bool {
    get_u32(device, kAudioDevicePropertyDeviceIsAlive, None).is_ok_and(|v| v != 0)
        && nominal_rate(device).is_none_or(|now| now == rate)
}

fn nominal_rate(device: Object) -> Option<f64> {
    // SAFETY: every bit pattern is an `f64`.
    unsafe { get(device, kAudioDevicePropertyNominalSampleRate, None) }.ok()
}
