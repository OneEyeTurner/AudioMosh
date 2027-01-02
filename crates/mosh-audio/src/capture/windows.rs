//! WASAPI process loopback, on build 20348 and later (Windows 11 and Windows Server 2022).
//!
//! `list_apps` reads the audio sessions of the default render endpoint. `open` activates one
//! loopback `IAudioClient` per chosen process (its whole process tree), or a single one that
//! excludes AudioMosh's own tree, and one thread drains them all into a `loopback::Mixer` that
//! feeds the ring. For chosen apps a second thread watches the session volume of each tree and
//! hands the mixer the gains that undo it. Input devices are not here: `device` takes them
//! through `cpal`.
//!
//! All the unsafe code of Windows capture is in this file and in `probe`, the test of whether a
//! player can be silenced here.

use super::convert::write_ring;
use super::gain::Gains;
use super::loopback::{self, Mixer, Session, SessionVolume};
use super::{AppInfo, CaptureError, CaptureTarget, selected};
use crate::playing::aumid::Proc;
use rtrb::Producer;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Management::Deployment::PackageManager;
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{
    E_POINTER, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, ERROR_NOT_FOUND, ERROR_SUCCESS,
    ERROR_TIMEOUT, HANDLE, S_OK, WAIT_FAILED, WAIT_OBJECT_0, WIN32_ERROR,
};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, ActivateAudioInterfaceAsync, AudioSessionDisconnectReason,
    AudioSessionState, AudioSessionStateActive, AudioSessionStateExpired,
    IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
    IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
    IAudioSessionControl, IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionEvents,
    IAudioSessionEvents_Impl, IAudioSessionManager2, IChannelAudioVolume, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, PROCESS_LOOPBACK_MODE,
    PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, eMultimedia, eRender,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::Storage::Packaging::Appx::GetPackageFullName;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{
    BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, OpenProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{
    BOOL, GUID, HRESULT, HSTRING, IUnknown, Interface, Owned, PCWSTR, PWSTR, Ref, implement, w,
};

pub(crate) mod probe;

/// Process loopback needs this build, which is Windows Server 2022 and Windows 11 and later.
const MIN_BUILD: u32 = 20_348;
/// `WaitForMultipleObjects` waits on 64 handles at most, and each client has one event.
const MAX_CLIENTS: usize = 64;
/// Also bounds how late a stop is noticed.
const POLL_MS: u32 = 20;
const ACTIVATE_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the session watch looks for sessions that started since.
const RESCAN: Duration = Duration::from_millis(500);

fn step(what: &'static str) -> impl FnOnce(windows::core::Error) -> CaptureError {
    move |e| CaptureError::Backend(format!("{what}: {e}"))
}

/// Declare it before any COM object on the thread: `CoUninitialize` unloads the thread's COM
/// DLLs, so objects must be released first.
struct Com(PhantomData<*const ()>);

impl Com {
    fn init() -> Result<Com, CaptureError> {
        // SAFETY: no pointers are passed. `Drop` pairs this call with `CoUninitialize` on the
        // same thread, because `Com` is not `Send`.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(step("initialize COM"))?;
        Ok(Com(PhantomData))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: `init` succeeded on this thread.
        unsafe { CoUninitialize() }
    }
}

/// Registers the thread with the multimedia scheduler. A loopback client buffers about 30 ms in
/// event mode, so a thread that a busy CPU holds off longer loses audio.
struct Boost(HANDLE);

impl Boost {
    fn new() -> Option<Boost> {
        let mut task = 0u32;
        // SAFETY: `task` is valid for the call, and `Drop` reverts the handle it returns.
        unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }
            .ok()
            .map(Boost)
    }
}

impl Drop for Boost {
    fn drop(&mut self) {
        // SAFETY: the handle came from `AvSetMmThreadCharacteristicsW` on this thread.
        let _ = unsafe { AvRevertMmThreadCharacteristics(self.0) };
    }
}

/// Windows' major version, minor version and build. `None` when it will not say.
fn version() -> Option<(u32, u32, u32)> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid OSVERSIONINFOW with its size set, which RtlGetVersion fills in.
    let status = unsafe { RtlGetVersion(&mut info) };
    status
        .is_ok()
        .then_some((info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber))
}

fn check_version() -> Result<(), CaptureError> {
    if version().is_some_and(|(_, _, build)| build < MIN_BUILD) {
        return Err(CaptureError::OsTooOld(
            "Windows 11, or Windows Server 2022 build 20348 or later",
        ));
    }
    Ok(())
}

/// # Safety
/// `p` is null or a string from `CoTaskMemAlloc` that nothing else frees.
pub(crate) unsafe fn take_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the caller's contract: `p` is a NUL-terminated string that is ours to free.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast_const().cast()));
        s
    }
}

pub(crate) fn image_path(pid: u32) -> Option<String> {
    // SAFETY: the handle is ours and `Owned` closes it. `buf` and `len` describe the same
    // 1024 `u16`s, and the call writes at most `len` of them and sets `len` to the count.
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// A call that reads one string of a process's package, such as `GetPackageFamilyName`.
pub(crate) type PackageString = unsafe fn(HANDLE, *mut u32, Option<PWSTR>) -> WIN32_ERROR;

/// What each of `calls` says of process `pid`: `None` for an unpackaged process, one that cannot
/// be opened, or a string the call does not have for it.
pub(crate) fn package_strings<const N: usize>(
    pid: u32,
    calls: [PackageString; N],
) -> [Option<String>; N] {
    // SAFETY: the handle is ours and `Owned` closes it. `buf` holds `len` u16s, and each call
    // writes at most that many and sets `len` to the count, its NUL included.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return [const { None }; N];
        };
        let process = Owned::new(process);
        calls.map(|call| {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            if call(*process, &mut len, Some(PWSTR(buf.as_mut_ptr()))) != ERROR_SUCCESS {
                return None;
            }
            let chars = buf.get(..(len as usize).saturating_sub(1))?;
            Some(String::from_utf16_lossy(chars)).filter(|s| !s.is_empty())
        })
    }
}

/// The name Windows shows for the package of process `pid`, such as "Apple Music". `None` for an
/// unpackaged process. A name found is kept for the life of the process. A lookup that fails is
/// tried again, and the names are not held locked while Windows answers.
pub(crate) fn package_name(pid: u32) -> Option<String> {
    static NAMES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let names = || NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    let [full] = package_strings(pid, [GetPackageFullName]);
    let full = full?;
    if let Some(name) = names().get(&full) {
        return Some(name.clone());
    }
    let name = display_name(&full)?;
    names().insert(full, name.clone());
    Some(name)
}

/// The display name of the package with this full name, among the user's packages.
fn display_name(full: &str) -> Option<String> {
    let packages = PackageManager::new().ok()?;
    let package = packages
        .FindPackageByUserSecurityIdPackageFullName(&HSTRING::new(), &HSTRING::from(full))
        .ok()?;
    let name = package.DisplayName().ok()?.to_string_lossy();
    let name = name.trim();
    // A name Windows could not resolve stays a resource reference.
    (!name.is_empty() && !name.starts_with("ms-resource:")).then(|| name.to_owned())
}

fn session(list: &IAudioSessionEnumerator, i: i32) -> Option<Session> {
    // SAFETY: COM is initialized on this thread, `list` is a live enumerator, and each method
    // is called on an interface it returned. GetDisplayName's string is ours to free.
    let (pid, display_name) = unsafe {
        let control = list.GetSession(i).ok()?;
        if control.GetState().ok()? == AudioSessionStateExpired {
            return None;
        }
        let control2: IAudioSessionControl2 = control.cast().ok()?;
        if control2.IsSystemSoundsSession() == S_OK {
            return None;
        }
        (
            control2.GetProcessId().ok()?,
            take_string(control.GetDisplayName().ok()?),
        )
    };
    Some(Session {
        pid,
        display_name,
        exe: image_path(pid),
        package_name: package_name(pid),
    })
}

// shortcut: reads only the default render device's sessions, though process loopback captures
// any device; enumerate every render endpoint if apps on other devices go missing, or their
// volume is not undone.
/// The default render endpoint's session manager, or `None` when there is no output device.
fn session_manager(_com: &Com) -> Result<Option<IAudioSessionManager2>, CaptureError> {
    // SAFETY: `_com` has COM initialized on this thread, and each method is called on an
    // interface it returned.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL)
                .map_err(step("create the device enumerator"))?;
        let device = match enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) {
            Ok(device) => device,
            // No output device, or the audio service is not running: nothing is playing.
            Err(e) if e.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) => return Ok(None),
            Err(e) => return Err(step("find the default output device")(e)),
        };
        device
            .Activate(CLSCTX_ALL, None)
            .map(Some)
            .map_err(step("open the session manager"))
    }
}

fn sessions(com: &Com) -> Result<Vec<Session>, CaptureError> {
    let Some(manager) = session_manager(com)? else {
        return Ok(Vec::new());
    };
    // SAFETY: COM is initialized on this thread, and each method is called on an interface it
    // returned.
    unsafe {
        let list = manager
            .GetSessionEnumerator()
            .map_err(step("list the sessions"))?;
        let count = list.GetCount().map_err(step("count the sessions"))?;
        Ok((0..count).filter_map(|i| session(&list, i)).collect())
    }
}

pub fn list_apps() -> Result<Vec<AppInfo>, CaptureError> {
    check_version()?;
    let own = std::process::id();
    // A thread of its own, because the caller's may be an STA, and COM refuses to switch it.
    std::thread::scope(|s| {
        s.spawn(|| {
            let com = Com::init()?;
            sessions(&com).map(|ss| loopback::apps(&ss, own))
        })
        .join()
    })
    .unwrap_or_else(|_| {
        Err(CaptureError::Backend(
            "listing the sessions panicked".into(),
        ))
    })
}

/// There is no known way to see a Discord screen share on Windows.
pub fn discord_share_active() -> Result<bool, CaptureError> {
    Ok(false)
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(
        &self,
        _operation: Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// Wakes the session watch when a watched session's volume, mute or state changes. Windows calls
/// it on a thread of its own.
#[implement(IAudioSessionEvents)]
struct Changed(mpsc::Sender<()>);

impl Changed {
    fn wake(&self) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

impl IAudioSessionEvents_Impl for Changed_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> windows::core::Result<()> {
        self.wake()
    }

    fn OnChannelVolumeChanged(
        &self,
        _: u32,
        _: *const f32,
        _: u32,
        _: *const GUID,
    ) -> windows::core::Result<()> {
        self.wake()
    }

    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnStateChanged(&self, _: AudioSessionState) -> windows::core::Result<()> {
        self.wake()
    }

    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> windows::core::Result<()> {
        self.wake()
    }
}

/// A session of a captured tree: its volume controls, and the events it sends the watch.
struct Watched {
    id: String,
    /// Its tree's index in the watch's roots.
    root: usize,
    control: IAudioSessionControl,
    simple: ISimpleAudioVolume,
    channels: Option<IChannelAudioVolume>,
    events: IAudioSessionEvents,
}

impl Watched {
    /// `None` once the session has expired, or when Windows will not say.
    fn volume(&self) -> Option<SessionVolume> {
        // SAFETY: COM is initialized on this thread, which got these interfaces.
        unsafe {
            let state = self.control.GetState().ok()?;
            if state == AudioSessionStateExpired {
                return None;
            }
            // A mono session's one channel feeds both sides.
            let channel = |i: u32| {
                let c = self.channels.as_ref()?;
                let n = c.GetChannelCount().ok()?;
                c.GetChannelVolume(i.min(n.checked_sub(1)?)).ok()
            };
            Some(SessionVolume {
                master: self.simple.GetMasterVolume().ok()?,
                channels: [channel(0).unwrap_or(1.0), channel(1).unwrap_or(1.0)],
                mute: self.simple.GetMute().ok()?.as_bool(),
                active: state == AudioSessionStateActive,
            })
        }
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        // SAFETY: this thread registered `events` on `control`.
        let _ = unsafe {
            self.control
                .UnregisterAudioSessionNotification(&self.events)
        };
    }
}

/// Brings `watched` up to the sessions the endpoint has now: drops the gone ones, and watches
/// each new one in the tree of one of `roots`. `ignored` holds the sessions of other apps, so
/// they are looked at once.
fn rescan(
    manager: &IAudioSessionManager2,
    roots: &[u32],
    wake: &mpsc::Sender<()>,
    watched: &mut Vec<Watched>,
    ignored: &mut HashSet<String>,
) -> windows::core::Result<()> {
    // SAFETY: COM is initialized on this thread, each method is called on an interface it
    // returned, and GetSessionInstanceIdentifier's string is ours to free.
    unsafe {
        let list = manager.GetSessionEnumerator()?;
        let (mut seen, mut fresh) = (HashSet::new(), Vec::new());
        for i in 0..list.GetCount()? {
            let Ok(control) = list.GetSession(i) else {
                continue;
            };
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(id) = control2
                .GetSessionInstanceIdentifier()
                .map(|p| take_string(p))
            else {
                continue;
            };
            if !ignored.contains(&id) && !watched.iter().any(|w| w.id == id) {
                fresh.push((id.clone(), control, control2));
            }
            seen.insert(id);
        }
        watched.retain(|w| seen.contains(&w.id));
        ignored.retain(|id| seen.contains(id));
        if fresh.is_empty() {
            return Ok(());
        }
        // Without the process tree every session would look foreign: try them again next time.
        let Ok(parents) = parents() else {
            return Ok(());
        };
        for (id, control, control2) in fresh {
            let root = match control2.GetProcessId() {
                Ok(pid) if control2.IsSystemSoundsSession() != S_OK => {
                    loopback::root_of(pid, roots, &parents)
                }
                _ => None,
            };
            let (Some(root), Ok(simple)) = (root, control.cast::<ISimpleAudioVolume>()) else {
                ignored.insert(id);
                continue;
            };
            let events: IAudioSessionEvents = Changed(wake.clone()).into();
            if control.RegisterAudioSessionNotification(&events).is_ok() {
                watched.push(Watched {
                    id,
                    root,
                    channels: control.cast().ok(),
                    control,
                    simple,
                    events,
                });
            }
        }
    }
    Ok(())
}

/// Keeps `output` at the default output device's id and session manager, or None while there is
/// none. Returns whether it changed.
fn follow_default(
    enumerator: &IMMDeviceEnumerator,
    output: &mut Option<(String, IAudioSessionManager2)>,
) -> windows::core::Result<bool> {
    // SAFETY: COM is initialized on this thread, each method is called on an interface it
    // returned, and GetId's string is ours to free.
    unsafe {
        let device = match enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) {
            Ok(device) => device,
            Err(e) if e.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) => {
                return Ok(output.take().is_some());
            }
            Err(e) => return Err(e),
        };
        let id = take_string(device.GetId()?);
        if output.as_ref().is_some_and(|(was, _)| *was == id) {
            return Ok(false);
        }
        *output = Some((id, device.Activate(CLSCTX_ALL, None)?));
        Ok(true)
    }
}

/// Puts every gain back to 1 when the watch ends, however it ends, so no stale boost or silence
/// outlives it.
struct Unity<'a>(&'a [Arc<Gains<2>>]);

impl Drop for Unity<'_> {
    fn drop(&mut self) {
        for g in self.0 {
            g.store(&[1.0, 1.0]);
        }
    }
}

/// Keeps `gains[i]` at the gains that undo the session volume of the tree of `roots[i]` until
/// `stop`. It rescans the default output's sessions every [`RESCAN`], following the default
/// device when it changes, and recomputes whenever a session wakes it. Sends on `ready` once the
/// gains are first set. While the sessions cannot be read, such as while the device changes, the
/// gains are 1 and the next rescan tries again.
fn watch_sessions(
    roots: &[u32],
    gains: &[Arc<Gains<2>>],
    wake: (mpsc::Sender<()>, mpsc::Receiver<()>),
    stop: &AtomicBool,
    ready: mpsc::Sender<()>,
) -> Result<(), CaptureError> {
    let _unity = Unity(gains);
    let _com = Com::init()?;
    // SAFETY: `_com` has COM initialized on this thread.
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL) }
            .map_err(step("create the device enumerator"))?;
    let (tx, rx) = wake;
    let (mut watched, mut ignored, mut volumes) = (Vec::new(), HashSet::new(), Vec::new());
    let (mut ready, mut output, mut last_scan) = (Some(ready), None, None::<Instant>);
    while !stop.load(Ordering::Relaxed) {
        if last_scan.is_none_or(|t| t.elapsed() >= RESCAN) {
            last_scan = Some(Instant::now());
            let scanned = follow_default(&enumerator, &mut output).and_then(|changed| {
                if changed {
                    watched.clear();
                    ignored.clear();
                }
                match &output {
                    Some((_, manager)) => rescan(manager, roots, &tx, &mut watched, &mut ignored),
                    None => Ok(()),
                }
            });
            if scanned.is_err() {
                output = None;
                watched.clear();
                ignored.clear();
            }
        }
        for (i, g) in gains.iter().enumerate() {
            volumes.clear();
            volumes.extend(
                watched
                    .iter()
                    .filter(|w| w.root == i)
                    .filter_map(Watched::volume),
            );
            g.store(&loopback::undo_sessions(&volumes));
        }
        if let Some(ready) = ready.take() {
            let _ = ready.send(());
        }
        // A session's wake recomputes the gains, and never holds off the next rescan.
        let wait = last_scan.map_or(Duration::ZERO, |t| RESCAN.saturating_sub(t.elapsed()));
        if rx.recv_timeout(wait).is_ok() {
            while rx.try_recv().is_ok() {}
        }
    }
    Ok(())
}

/// A process-loopback client has no mix format, so the caller must initialize it with an
/// explicit one.
fn activate(pid: u32, mode: PROCESS_LOOPBACK_MODE) -> windows::core::Result<IAudioClient> {
    let mut params = Box::new(AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: mode,
            },
        },
    });
    // A blob that points at `params`. It is never dropped: dropping a PROPVARIANT frees its
    // blob, and `params` is not COM's to free.
    let variant = Box::new(ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: (&raw mut *params).cast::<u8>(),
                    },
                },
            }),
        },
    }));
    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Activated(tx).into();
    // SAFETY: `params` and `variant` are on the heap and outlive Windows' use of them: they are
    // freed only after the call fails or Windows calls back, and never if it does not call back
    // in time. `handler` is a live COM object.
    let operation = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(std::ptr::from_ref(&**variant)),
            &handler,
        )?
    };
    if rx.recv_timeout(ACTIVATE_TIMEOUT).is_err() {
        // Windows may still read them.
        std::mem::forget((params, variant));
        return Err(windows::core::Error::from(ERROR_TIMEOUT.to_hresult()));
    }
    let mut result = HRESULT(0);
    let mut client: Option<IUnknown> = None;
    // SAFETY: both out pointers are valid for the call.
    unsafe { operation.GetActivateResult(&mut result, &mut client)? };
    result.ok()?;
    client
        .ok_or_else(|| windows::core::Error::from(E_POINTER))?
        .cast::<IAudioClient>()
}

/// 48 kHz stereo `f32`, what every client here captures.
const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
    nChannels: 2,
    nSamplesPerSec: 48_000,
    nAvgBytesPerSec: 48_000 * 8,
    nBlockAlign: 8,
    wBitsPerSample: 32,
    cbSize: 0,
};

/// A started loopback client of [`FORMAT`], and the event it signals.
fn connect(
    pid: u32,
    mode: PROCESS_LOOPBACK_MODE,
) -> Result<(IAudioClient, IAudioCaptureClient, Owned<HANDLE>), CaptureError> {
    // SAFETY: the event is an open handle that `Owned` closes. It is created before `audio`, so
    // it is closed after `audio` is released, here and in `Client` (field order).
    let event = unsafe {
        Owned::new(
            CreateEventW(None, false, false, PCWSTR::null()).map_err(step("create an event"))?,
        )
    };
    let audio = activate(pid, mode).map_err(step("activate process loopback"))?;
    // SAFETY: COM is initialized on this thread, and `FORMAT` is valid for the call.
    let capture = unsafe {
        // Event-driven shared mode takes no buffer length or period: the engine picks them.
        audio
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK
                    | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                0,
                0,
                &FORMAT,
                None,
            )
            .map_err(step("initialize the loopback client"))?;
        audio
            .SetEventHandle(*event)
            .map_err(step("set the event"))?;
        let capture = audio
            .GetService::<IAudioCaptureClient>()
            .map_err(step("get the capture client"))?;
        audio.Start().map_err(step("start the capture"))?;
        capture
    };
    Ok((audio, capture, event))
}

fn exited(process: &Owned<HANDLE>) -> bool {
    // SAFETY: the handle is open as long as `process` is.
    WAIT_OBJECT_0 == unsafe { WaitForSingleObject(**process, 0) }
}

struct Client {
    audio: IAudioClient,
    capture: IAudioCaptureClient,
    event: Owned<HANDLE>,
    process: Option<Owned<HANDLE>>,
    ended: bool,
    /// The gains that undo its tree's session volume, when the session watch keeps them.
    gains: Option<Arc<Gains<2>>>,
}

impl Client {
    /// `None` when process `pid` has exited, so there is nothing of it to capture.
    fn start(pid: u32, mode: PROCESS_LOOPBACK_MODE) -> Result<Option<Client>, CaptureError> {
        // Opened first, so the pid cannot pass to a new process before the capture starts.
        let process = if mode == PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE {
            // SAFETY: the handle is ours and `Owned` closes it.
            match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid).map(|h| Owned::new(h)) } {
                Ok(process) => Some(process),
                Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(None),
                Err(e) => return Err(step("open the app's process")(e)),
            }
        } else {
            None
        };
        match connect(pid, mode) {
            Ok((audio, capture, event)) => Ok(Some(Client {
                audio,
                capture,
                event,
                process,
                ended: false,
                gains: None,
            })),
            Err(_) if process.as_ref().is_some_and(exited) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn drain(&mut self, out: &mut Vec<f32>) -> windows::core::Result<()> {
        drain(&self.capture, out)
    }

    fn process_exited(&self) -> bool {
        self.process.as_ref().is_some_and(exited)
    }
}

/// Appends every packet `capture`, a client of [`FORMAT`], holds now to `out`.
fn drain(capture: &IAudioCaptureClient, out: &mut Vec<f32>) -> windows::core::Result<()> {
    // SAFETY: GetBuffer hands out `frames` frames of 8 bytes each, valid until the matching
    // ReleaseBuffer. A silent packet's bytes are undefined, so they are never read.
    unsafe {
        while capture.GetNextPacketSize()? > 0 {
            let mut data = std::ptr::null_mut();
            let (mut frames, mut flags) = (0u32, 0u32);
            capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            let frames_len = frames as usize;
            if data.is_null() || flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 {
                out.resize(out.len() + frames_len * 2, 0.0);
            } else {
                let bytes = std::slice::from_raw_parts(data, frames_len * 8);
                out.extend(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b)),
                );
            }
            capture.ReleaseBuffer(frames)?;
            if frames == 0 {
                break;
            }
        }
    }
    Ok(())
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: COM is initialized on this thread, the one that created the client.
        let _ = unsafe { self.audio.Stop() };
    }
}

/// Every process: its pid, its parent's, and its executable's name without `.exe`.
pub(crate) fn processes() -> Result<Vec<Proc>, CaptureError> {
    // SAFETY: the snapshot handle is ours and `Owned` closes it. `entry` is a PROCESSENTRY32W
    // with its size set, which both calls fill in.
    unsafe {
        let snapshot = Owned::new(
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(step("list the processes"))?,
        );
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        Process32FirstW(*snapshot, &mut entry).map_err(step("read the process list"))?;
        let mut processes = Vec::new();
        loop {
            let name = entry.szExeFile.split(|&c| c == 0).next().unwrap_or(&[]);
            processes.push(Proc {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                binary: loopback::without_exe(&String::from_utf16_lossy(name)).to_owned(),
            });
            // A partial list could miss an ancestor of AudioMosh and let it be captured.
            match Process32NextW(*snapshot, &mut entry) {
                Ok(()) => {}
                Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(processes),
                Err(e) => return Err(step("read the process list")(e)),
            }
        }
    }
}

pub(crate) fn parents() -> Result<HashMap<u32, u32>, CaptureError> {
    let processes = processes()?.into_iter();
    Ok(processes.map(|p| (p.pid, p.parent)).collect())
}

fn jobs(
    com: &Com,
    target: &CaptureTarget,
) -> Result<Vec<(u32, PROCESS_LOOPBACK_MODE)>, CaptureError> {
    let own = std::process::id();
    // Windows excludes one process tree at most, so Discord stays in.
    if let CaptureTarget::EverythingExcept(_) = target {
        return Ok(vec![(
            own,
            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
        )]);
    }
    let picked = selected(&loopback::apps(&sessions(com)?, own), target, own);
    let roots = loopback::roots(&picked, &parents()?, own);
    if roots.is_empty() {
        return Err(CaptureError::Backend(if picked.is_empty() {
            "no app that plays audio matches, and apps that start later are not followed".into()
        } else {
            "every app that matches is left out: an ancestor of AudioMosh, such as the terminal \
             that started it, would capture AudioMosh's own playback"
                .into()
        }));
    }
    if roots.len() > MAX_CLIENTS {
        return Err(CaptureError::Backend(format!(
            "shortcut: at most {MAX_CLIENTS} apps at once, because one thread waits on one event each; give each its own thread to go past WaitForMultipleObjects' limit"
        )));
    }
    Ok(roots
        .into_iter()
        .map(|pid| (pid, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE))
        .collect())
}

fn capture(
    clients: &mut [Client],
    ring: &mut Producer<f32>,
    dropped: &AtomicU64,
    stop: &AtomicBool,
) {
    let events: Vec<HANDLE> = clients.iter().map(|c| *c.event).collect();
    let (start, mut mixer) = (Instant::now(), Mixer::new(clients.len()));
    let (mut packet, mut mixed) = (Vec::new(), Vec::new());
    while !stop.load(Ordering::Relaxed) {
        // SAFETY: `events` holds open event handles that `clients` owns and keeps open.
        if unsafe { WaitForMultipleObjects(&events, false, POLL_MS) } == WAIT_FAILED {
            break;
        }
        let now = start.elapsed().as_millis() as u64;
        for (i, client) in clients.iter_mut().enumerate().filter(|(_, c)| !c.ended) {
            if let Some(gains) = &client.gains {
                mixer.set_gains(i, gains.load());
            }
            packet.clear();
            let drained = client.drain(&mut packet);
            mixer.push(i, &packet, now);
            if drained.is_err() || client.process_exited() {
                client.ended = true;
                mixer.end(i);
            }
        }
        mixer.mix(now, &mut mixed);
        write_ring(ring, dropped, &mixed);
        mixed.clear();
        if clients.iter().all(|c| c.ended) {
            break;
        }
    }
}

fn run(
    target: &CaptureTarget,
    mut ring: Producer<f32>,
    dropped: &AtomicU64,
    stop: &AtomicBool,
    ready: &mpsc::Sender<Result<(), CaptureError>>,
) -> Result<(), CaptureError> {
    let com = Com::init()?;
    let _boost = Boost::new();
    let jobs = jobs(&com, target)?;
    // Everything-except's one client hears every app but AudioMosh, so no one session volume
    // applies to it: it stays at gain 1.
    let roots: Vec<u32> = jobs
        .iter()
        .filter(|(_, mode)| *mode == PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE)
        .map(|(pid, _)| *pid)
        .collect();
    let gains: Vec<_> = roots.iter().map(|_| Arc::new(Gains::new(1.0))).collect();
    let mut clients = Vec::new();
    for (pid, mode) in jobs {
        if let Some(mut client) = Client::start(pid, mode)? {
            client.gains = roots
                .iter()
                .position(|&r| r == pid)
                .map(|i| gains[i].clone());
            clients.push(client);
        }
    }
    if clients.is_empty() {
        return Err(CaptureError::Backend(
            "every matching app quit before its capture started".into(),
        ));
    }
    let (watch_stop, (wake, woken)) = (AtomicBool::new(false), mpsc::channel());
    std::thread::scope(|s| {
        // Stops the watch when this closure ends, a panic in `capture` included, so the scope
        // never waits on it forever.
        let _stop_watch = StopWatch(&watch_stop, wake.clone());
        if !roots.is_empty() {
            let (set, first) = mpsc::channel();
            let (roots, gains, watch_stop, wake) = (&roots, &gains, &watch_stop, wake.clone());
            s.spawn(move || watch_sessions(roots, gains, (wake, woken), watch_stop, set));
            // Until the first gains, or the watch fails, the apps pass at gain 1.
            let _ = first.recv_timeout(Duration::from_secs(1));
        }
        let _ = ready.send(Ok(()));
        capture(&mut clients, &mut ring, dropped, stop);
    });
    Ok(())
}

/// Sets the watch's stop flag and wakes it, on drop.
struct StopWatch<'a>(&'a AtomicBool, mpsc::Sender<()>);

impl Drop for StopWatch<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        let _ = self.1.send(());
    }
}

pub struct Handle {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn open(
    target: CaptureTarget,
    ring: Producer<f32>,
    dropped: Arc<AtomicU64>,
) -> Result<Handle, CaptureError> {
    check_version()?;
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("mosh-capture".into())
        .spawn({
            let stop = stop.clone();
            move || {
                if let Err(e) = run(&target, ring, &dropped, &stop, &ready_tx) {
                    let _ = ready_tx.send(Err(e));
                }
            }
        })
        .map_err(|e| CaptureError::Backend(e.to_string()))?;
    let handle = Handle {
        stop,
        thread: Some(thread),
    };
    ready_rx
        .recv()
        .map_err(|_| CaptureError::Backend("capture thread exited".into()))??;
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_apps_does_not_panic_and_never_lists_audiomosh_or_system_sounds() {
        // A CI runner has no sound card, so an empty list or an error is as good as a list.
        if let Ok(apps) = list_apps() {
            let own = std::process::id();
            assert!(apps.iter().all(|a| a.pid != Some(own) && a.pid != Some(0)));
        }
    }

    #[test]
    fn everything_except_excludes_exactly_our_own_tree() {
        let t = CaptureTarget::EverythingExcept(super::super::default_exclusions());
        assert_eq!(
            jobs(&Com::init().unwrap(), &t).unwrap(),
            [(
                std::process::id(),
                PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
            )]
        );
    }

    #[test]
    fn our_own_parent_is_in_the_process_list() {
        let parents = parents().unwrap();
        let ours = parents[&std::process::id()];
        assert!(parents.contains_key(&ours), "parent {ours} is not listed");
    }

    /// Process loopback streams even when nothing plays, so this runs on a CI runner with no
    /// sound card. A real tone is the `live` tests' job.
    #[test]
    fn everything_except_audiomosh_streams_and_stops_on_drop() {
        let target = CaptureTarget::EverythingExcept(super::super::default_exclusions());
        let mut cap = match super::super::open(target) {
            Ok(cap) => cap,
            Err(CaptureError::OsTooOld(_)) => return,
            Err(e) => panic!("{e}"),
        };
        let (mut got, end) = (Vec::new(), Instant::now() + Duration::from_secs(5));
        while got.len() < 48_000 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
            cap.read(&mut got);
        }
        assert!(got.len() >= 48_000, "only {} samples", got.len());
        assert!(cap.is_running());
        assert_eq!(cap.dropped(), 0);
        let dropping = Instant::now();
        drop(cap);
        assert!(dropping.elapsed() < Duration::from_secs(2));
    }

    /// The session volume of process `pid` on the default output, set for a test. Windows keeps
    /// a program's volume for its next sessions, so the drop puts back the level and mute it had.
    struct SessionLevel {
        simple: ISimpleAudioVolume,
        was: (f32, bool),
    }

    impl SessionLevel {
        fn of(com: &Com, pid: u32) -> SessionLevel {
            let manager = session_manager(com).unwrap().expect("an output device");
            // SAFETY: COM is initialized on this thread, and each method is called on an
            // interface it returned.
            unsafe {
                let list = manager.GetSessionEnumerator().unwrap();
                let simple: ISimpleAudioVolume = (0..list.GetCount().unwrap())
                    .find_map(|i| {
                        let control = list.GetSession(i).ok()?;
                        let control2: IAudioSessionControl2 = control.cast().ok()?;
                        (control2.GetProcessId().ok()? == pid).then_some(control.cast().ok()?)
                    })
                    .expect("a session of the player");
                let was = (
                    simple.GetMasterVolume().unwrap(),
                    simple.GetMute().unwrap().as_bool(),
                );
                // A Ctrl-C skips the drop, and Windows keeps the level for the program's next
                // sessions, so say what to put back in the Volume Mixer.
                println!(
                    "pid {pid} played at session volume {:.2}{} before the test",
                    was.0,
                    if was.1 { ", muted" } else { "" }
                );
                SessionLevel { simple, was }
            }
        }

        fn set(&self, level: f32, mute: bool) {
            // SAFETY: as in `of`, on the same thread.
            unsafe {
                self.simple
                    .SetMasterVolume(level, std::ptr::null())
                    .unwrap();
                self.simple.SetMute(mute, std::ptr::null()).unwrap();
            }
        }
    }

    impl Drop for SessionLevel {
        fn drop(&mut self) {
            // SAFETY: as in `of`, on the same thread.
            unsafe {
                let _ = self.simple.SetMasterVolume(self.was.0, std::ptr::null());
                let _ = self.simple.SetMute(self.was.1, std::ptr::null());
            }
        }
    }

    mod live {
        use super::super::super::{AppMatch, Capture, CaptureTarget, open};
        use super::super::{
            Client, Com, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, WaitForSingleObject,
            list_apps,
        };
        use super::SessionLevel;
        use crate::codec::testutil::{left, peak, sine_stereo, wav};
        use std::process::{Child, Command};
        use std::time::{Duration, Instant};

        fn quoted(s: &str) -> String {
            format!("'{}'", s.replace('\'', "''"))
        }

        fn powershell(script: &str) -> Command {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
            c
        }

        /// A PowerShell script that plays `hz` for 20 s.
        fn player(hz: f64) -> String {
            let path = std::env::temp_dir().join(format!("audiomosh-p20-{hz}.wav"));
            let tone = sine_stereo(hz, 48_000.0, 0.5, 0, 48_000 * 20);
            std::fs::write(&path, wav(48_000, &tone)).unwrap();
            format!(
                "(New-Object System.Media.SoundPlayer {}).PlaySync()",
                quoted(&path.display().to_string())
            )
        }

        /// Players in AudioMosh's process tree are its children. WMI starts the others, so their
        /// parent is WmiPrvSE.
        struct Players {
            ours: Vec<Child>,
            outside: Vec<u32>,
        }

        impl Players {
            fn start(ours: &[f64], outside: &[f64]) -> Self {
                let mut players = Players {
                    ours: Vec::new(),
                    outside: Vec::new(),
                };
                for &hz in ours {
                    players
                        .ours
                        .push(powershell(&player(hz)).spawn().expect("powershell"));
                }
                for &hz in outside {
                    let create = format!(
                        "$e = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes({})); \
                         $r = Invoke-CimMethod Win32_Process -MethodName Create -Arguments \
                         @{{CommandLine = $PSHOME + '\\powershell.exe -NoProfile -NonInteractive \
                         -EncodedCommand ' + $e}}; '' + $r.ReturnValue + ' ' + $r.ProcessId",
                        quoted(&player(hz))
                    );
                    let out = powershell(&create).output().expect("powershell");
                    let text = String::from_utf8_lossy(&out.stdout);
                    match text.split_whitespace().collect::<Vec<_>>()[..] {
                        ["0", pid] => players.outside.push(pid.parse().unwrap()),
                        _ => panic!(
                            "Win32_Process.Create failed: {text} {}",
                            String::from_utf8_lossy(&out.stderr)
                        ),
                    }
                }
                let end = Instant::now() + Duration::from_secs(15);
                loop {
                    let apps = list_apps().unwrap();
                    let sessions = apps
                        .iter()
                        .filter(|a| a.binary.as_deref() == Some("powershell"))
                        .count();
                    println!("{sessions} powershell sessions among {apps:?}");
                    if sessions >= ours.len() + outside.len() {
                        return players;
                    }
                    assert!(Instant::now() < end, "powershell never played a sound");
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        }

        impl Drop for Players {
            fn drop(&mut self) {
                for p in &mut self.ours {
                    let _ = p.kill();
                    let _ = p.wait();
                }
                for pid in &self.outside {
                    let _ = Command::new("taskkill")
                        .args(["/PID", &pid.to_string(), "/F"])
                        .output();
                }
            }
        }

        /// The pitch and level heard near each tone, ours first. `None` without `MOSH_TEST_TONE`.
        fn hear(target: CaptureTarget, ours: &[f64], outside: &[f64]) -> Option<Vec<(f64, f64)>> {
            if std::env::var_os("MOSH_TEST_TONE").is_none() {
                println!("skipped: set MOSH_TEST_TONE=1 to play the test tones");
                return None;
            }
            let _players = Players::start(ours, outside);
            let mut cap = open(target).unwrap();
            let (mut all, start) = (Vec::new(), Instant::now());
            let end = start + Duration::from_secs(10);
            while all.len() < 48_000 * 2 * 3 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
                cap.read(&mut all);
            }
            println!(
                "{} samples in {:?}, dropped {}, running {}",
                all.len(),
                start.elapsed(),
                cap.dropped(),
                cap.is_running()
            );
            assert!(all.len() >= 48_000 * 2 * 3, "only {} samples", all.len());
            let mono = left(&all[48_000..48_000 * 2 * 3]);
            let heard: Vec<_> = ours
                .iter()
                .chain(outside)
                .map(|hz| peak(&mono, 48_000.0, hz - 4.0, hz + 4.0))
                .collect();
            for (tone, (hz, amp)) in ours.iter().chain(outside).zip(&heard) {
                println!("{tone} Hz tone: heard {hz:.1} Hz at {amp:.3}");
            }
            Some(heard)
        }

        fn assert_heard(tones: &[f64], heard: &[(f64, f64)]) {
            for (tone, (hz, amp)) in tones.iter().zip(heard) {
                assert!(
                    (hz - tone).abs() <= 1.0 && *amp > 0.05,
                    "{tone} Hz: {hz} Hz at {amp}"
                );
            }
        }

        #[test]
        #[ignore = "plays tones aloud: stop any screen share with audio, then run with MOSH_TEST_TONE=1 and -- --ignored --test-threads=1"]
        fn captures_one_app_by_its_binary() {
            let target = CaptureTarget::Apps(vec![AppMatch::Binary("powershell".into())]);
            let Some(heard) = hear(target, &[440.0], &[]) else {
                return;
            };
            assert_heard(&[440.0], &heard);
        }

        #[test]
        #[ignore = "plays tones aloud: stop any screen share with audio, then run with MOSH_TEST_TONE=1 and -- --ignored --test-threads=1"]
        fn everything_except_audiomosh_leaves_out_its_child_and_hears_another_app() {
            let target = CaptureTarget::EverythingExcept(vec![]);
            let Some(heard) = hear(target, &[440.0], &[660.0]) else {
                return;
            };
            let (_, child) = heard[0];
            assert!(child < 0.01, "captured AudioMosh's own child at {child}");
            assert_heard(&[660.0], &heard[1..]);
        }

        /// The level of the `hz` tone over the next second, from 300 ms on, after a change: through
        /// `cap`, and from `raw`, a loopback client read straight, before any undo. A `raw` that
        /// sends nothing reads as silence.
        fn levels(cap: &mut Capture, raw: &mut Client, hz: f64) -> (f64, f64) {
            std::thread::sleep(Duration::from_millis(300));
            cap.read(&mut Vec::new());
            raw.drain(&mut Vec::new()).unwrap();
            let (mut got, mut raw_got) = (Vec::new(), Vec::new());
            let end = Instant::now() + Duration::from_secs(3);
            while got.len() < 48_000 * 2 && Instant::now() < end {
                // SAFETY: `raw` keeps its event open.
                unsafe { WaitForSingleObject(*raw.event, 50) };
                raw.drain(&mut raw_got).unwrap();
                cap.read(&mut got);
            }
            assert!(got.len() >= 48_000 * 2, "only {} samples", got.len());
            println!("{} samples before the undo", raw_got.len());
            let level = |s: &[f32]| peak(&left(s), 48_000.0, hz - 4.0, hz + 4.0).1;
            (level(&got), level(&raw_got))
        }

        /// Whether process loopback hears an app before or after its Volume Mixer slider and its
        /// mute has no Microsoft documentation. Undone right, the level holds at a quarter of the
        /// volume. If it comes back at a quarter, nothing undoes it; if it comes back louder,
        /// Windows captures before the slider and the undo must go. The capture sends silence for
        /// a muted tree whatever Windows does, so a second loopback client of the player's tree,
        /// read before any undo, shows whether Windows silences a muted session itself: an app on
        /// another output device keeps gain 1 and relies on that. It must hear the tone again once
        /// the session is unmuted, since it reads nothing as silence.
        #[test]
        #[ignore = "plays a tone aloud and turns powershell down in the Volume Mixer for a few seconds: stop any screen share with audio, then run with MOSH_TEST_TONE=1 and -- --ignored --test-threads=1"]
        fn undoes_the_session_volume_and_a_mute_stays_silent() {
            if std::env::var_os("MOSH_TEST_TONE").is_none() {
                println!("skipped: set MOSH_TEST_TONE=1 to play the test tone");
                return;
            }
            let com = Com::init().unwrap();
            let players = Players::start(&[440.0], &[]);
            let pid = players.ours[0].id();
            let session = SessionLevel::of(&com, pid);
            session.set(1.0, false);
            let target = CaptureTarget::Apps(vec![AppMatch::Binary("powershell".into())]);
            let mut cap = open(target).unwrap();
            let mut raw = Client::start(pid, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE)
                .unwrap()
                .expect("the player quit");
            let (full, raw_full) = levels(&mut cap, &mut raw, 440.0);
            session.set(0.25, false);
            let (quarter, raw_quarter) = levels(&mut cap, &mut raw, 440.0);
            session.set(1.0, true);
            let (muted, raw_muted) = levels(&mut cap, &mut raw, 440.0);
            // An empty read is silence too, so the second client must hear the tone again once
            // the session is unmuted: a client that stalled would pass the muted check.
            session.set(1.0, false);
            let (_, raw_back) = levels(&mut cap, &mut raw, 440.0);
            println!(
                "440 Hz at session volume 1: {full:.4}, at 0.25: {quarter:.4} ({:.2} dB), muted: {muted:.5}",
                20.0 * (quarter / full).log10()
            );
            println!(
                "before the undo: {raw_full:.4}, at 0.25: {raw_quarter:.4} ({:.2} dB), muted: {raw_muted:.5}, unmuted again: {raw_back:.4}",
                20.0 * (raw_quarter / raw_full).log10()
            );
            assert!(full > 0.05, "the tone is missing at full volume: {full}");
            assert!(
                raw_full > 0.05,
                "the tone is missing before the undo: {raw_full}"
            );
            assert!(
                (quarter / full - 1.0).abs() < 0.12,
                "at session volume 0.25 the level is {:.2} of full: 0.25 means it is not undone, more than 1 that Windows captures before the session volume",
                quarter / full
            );
            assert!(
                (raw_quarter / raw_full / 0.25 - 1.0).abs() < 0.12,
                "before the undo, session volume 0.25 reads {:.2} of full, not a quarter",
                raw_quarter / raw_full
            );
            assert!(muted < 0.001, "a muted session leaked at {muted}");
            assert!(
                raw_muted < 0.001,
                "process loopback heard a muted session at {raw_muted}: Windows applies the mute after it, so a muted app on another output device reaches friends"
            );
            assert!(
                raw_back > 0.05,
                "the second client heard nothing once the session was unmuted ({raw_back}), so its muted reading proves nothing"
            );
        }

        #[test]
        #[ignore = "plays tones aloud: stop any screen share with audio, then run with MOSH_TEST_TONE=1 and -- --ignored --test-threads=1"]
        fn mixes_two_apps() {
            let target = CaptureTarget::Apps(vec![AppMatch::Binary("powershell".into())]);
            let Some(heard) = hear(target, &[440.0, 660.0], &[]) else {
                return;
            };
            assert_heard(&[440.0, 660.0], &heard);
        }
    }
}
