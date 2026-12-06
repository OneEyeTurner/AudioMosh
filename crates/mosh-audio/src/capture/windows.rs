//! WASAPI process loopback, on Windows 10 build 20348 and later.
//!
//! `list_apps` reads the audio sessions of the default render endpoint. `open` activates one
//! loopback `IAudioClient` per chosen process (its whole process tree), or a single one that
//! excludes AudioMosh's own tree, and one thread drains them all into a `loopback::Mixer` that
//! feeds the ring. Input devices are not here: `device` takes them through `cpal`.
//!
//! All the unsafe code of Windows capture is in this file.

use super::loopback::{self, Mixer, Session};
use super::{AppInfo, CaptureError, CaptureTarget, selected, write_ring};
use rtrb::Producer;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{
    E_POINTER, ERROR_NOT_FOUND, ERROR_TIMEOUT, HANDLE, S_OK, WAIT_FAILED, WAIT_OBJECT_0,
};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, ActivateAudioInterfaceAsync, AudioSessionStateExpired,
    IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
    IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
    IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionManager2, IMMDeviceEnumerator,
    MMDeviceEnumerator, PROCESS_LOOPBACK_MODE, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, eMultimedia, eRender,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{
    BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, OpenProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HRESULT, IUnknown, Interface, Owned, PCWSTR, PWSTR, Ref, implement, w};

/// Process loopback needs this build, which is Windows Server 2022 and Windows 11 and later.
const MIN_BUILD: u32 = 20_348;
/// `WaitForMultipleObjects` waits on 64 handles at most, and each client has one event.
const MAX_CLIENTS: usize = 64;
/// How long the capture thread waits for audio before it looks again. It also bounds how late
/// a stop is noticed, and how late a silent stream is given up on.
const POLL_MS: u32 = 20;
const ACTIVATE_TIMEOUT: Duration = Duration::from_secs(5);
/// WASAPI buffer length in 100 ns units: one second, as Microsoft's loopback sample asks for.
const BUFFER_HNS: i64 = 10_000_000;

/// Maps a Windows error to a `CaptureError` that says which step failed.
fn step(what: &'static str) -> impl FnOnce(windows::core::Error) -> CaptureError {
    move |e| CaptureError::Backend(format!("{what}: {e}"))
}

/// Initializes COM for this thread as an MTA, and uninitializes it on drop. Declare it before
/// any COM object on the thread, so the objects are released first.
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

/// Registers the thread with the multimedia scheduler, as audio threads do. A loopback client
/// buffers about 30 ms in event mode, so a thread that a busy CPU holds off longer loses audio.
/// If the registration fails, the capture runs without the protection.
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

fn check_version() -> Result<(), CaptureError> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid OSVERSIONINFOW with its size set, which RtlGetVersion fills in.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status.is_ok() && info.dwBuildNumber < MIN_BUILD {
        return Err(CaptureError::Unsupported);
    }
    Ok(())
}

/// Reads a string WASAPI allocated with `CoTaskMemAlloc`, and frees it.
fn take_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` is a NUL-terminated string from COM's allocator, read once and freed once.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast_const().cast()));
        s
    }
}

/// The full path of the process's executable, if the process lets us ask.
fn image_path(pid: u32) -> Option<String> {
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

/// One session of the default render endpoint, or `None` when it ended or hides its process.
fn session(list: &IAudioSessionEnumerator, i: i32) -> Option<Session> {
    // SAFETY: COM is initialized on this thread, `list` is a live enumerator, and each method
    // is called on an interface it returned.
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
    })
}

/// The audio sessions of the default render device. Needs COM initialized on this thread. An
/// app that plays to another device is not listed, though process loopback could capture it.
fn sessions() -> Result<Vec<Session>, CaptureError> {
    // SAFETY: COM is initialized on this thread by the caller, and each method is called on an
    // interface it returned.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL)
                .map_err(step("create the device enumerator"))?;
        let device = match enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) {
            Ok(device) => device,
            // No output device, or the audio service is not running: nothing is playing.
            Err(e) if e.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) => return Ok(Vec::new()),
            Err(e) => return Err(step("find the default output device")(e)),
        };
        let manager: IAudioSessionManager2 = device
            .Activate(CLSCTX_ALL, None)
            .map_err(step("open the session manager"))?;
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
            let _com = Com::init()?;
            sessions().map(|ss| loopback::apps(&ss, own))
        })
        .join()
    })
    .unwrap_or_else(|_| {
        Err(CaptureError::Backend(
            "listing the sessions panicked".into(),
        ))
    })
}

/// Input devices are `device`'s, and `capture::list_input_devices` never asks this module.
pub fn list_input_devices() -> Result<Vec<String>, CaptureError> {
    Err(CaptureError::Unsupported)
}

/// There is no known way to see a Discord screen share on Windows.
pub fn discord_share_active() -> Result<bool, CaptureError> {
    Ok(false)
}

/// Tells `activate` that Windows finished activating the audio interface.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(
        &self,
        _operation: Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        // The receiver is gone only after a timeout, when nobody is waiting any more.
        let _ = self.0.send(());
        Ok(())
    }
}

/// A loopback client for the tree of process `pid`, or for everything but it. Such a client has
/// no mix format, so the caller must initialize it with an explicit one.
fn activate(pid: u32, mode: PROCESS_LOOPBACK_MODE) -> windows::core::Result<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: mode,
            },
        },
    };
    // A blob that points at `params`. It is never dropped: dropping a PROPVARIANT frees its
    // blob, and this one is on our stack.
    let variant = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: (&raw mut params).cast::<u8>(),
                    },
                },
            }),
        },
    });
    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Activated(tx).into();
    // SAFETY: `variant` and `params` live past the wait below, which ends only when Windows has
    // finished with them. `handler` is a live COM object.
    let operation = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(std::ptr::from_ref(&*variant)),
            &handler,
        )?
    };
    rx.recv_timeout(ACTIVATE_TIMEOUT)
        .map_err(|_| windows::core::Error::from(ERROR_TIMEOUT.to_hresult()))?;
    let mut result = HRESULT(0);
    let mut client: Option<IUnknown> = None;
    // SAFETY: both out pointers are valid for the call.
    unsafe { operation.GetActivateResult(&mut result, &mut client)? };
    result.ok()?;
    client
        .ok_or_else(|| windows::core::Error::from(E_POINTER))?
        .cast::<IAudioClient>()
}

/// One running loopback capture.
struct Client {
    audio: IAudioClient,
    capture: IAudioCaptureClient,
    event: Owned<HANDLE>,
    /// Set while the captured process is open, so its exit is seen.
    process: Option<Owned<HANDLE>>,
    ended: bool,
}

impl Client {
    /// Starts capturing 48 kHz stereo `f32` from process `pid`'s tree, or from everything else.
    fn start(pid: u32, mode: PROCESS_LOOPBACK_MODE) -> Result<Client, CaptureError> {
        let audio = activate(pid, mode).map_err(step("activate process loopback"))?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 48_000 * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // SAFETY: COM is initialized on this thread, `format` is valid for the call, and the
        // event is an open handle that `Owned` closes after `audio` is released (field order).
        let (event, capture) = unsafe {
            audio
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    BUFFER_HNS,
                    0,
                    &format,
                    None,
                )
                .map_err(step("initialize the loopback client"))?;
            let event = Owned::new(
                CreateEventW(None, false, false, PCWSTR::null())
                    .map_err(step("create an event"))?,
            );
            audio
                .SetEventHandle(*event)
                .map_err(step("set the event"))?;
            let capture = audio
                .GetService::<IAudioCaptureClient>()
                .map_err(step("get the capture client"))?;
            audio.Start().map_err(step("start the capture"))?;
            (event, capture)
        };
        // SAFETY: the handle is ours and `Owned` closes it. Excluding mode watches no process.
        let process = (mode == PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE)
            .then(|| unsafe {
                OpenProcess(PROCESS_SYNCHRONIZE, false, pid)
                    .ok()
                    .map(|h| Owned::new(h))
            })
            .flatten();
        Ok(Client {
            audio,
            capture,
            event,
            process,
            ended: false,
        })
    }

    /// Appends everything captured so far to `out` as interleaved stereo.
    fn drain(&mut self, out: &mut Vec<f32>) -> windows::core::Result<()> {
        // SAFETY: GetBuffer hands out `frames` frames of 8 bytes each, valid until the matching
        // ReleaseBuffer. A silent packet's bytes are undefined, so they are never read.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let mut data = std::ptr::null_mut();
                let (mut frames, mut flags) = (0u32, 0u32);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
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
                self.capture.ReleaseBuffer(frames)?;
                if frames == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    fn process_exited(&self) -> bool {
        self.process.as_ref().is_some_and(
            |p|
            // SAFETY: the handle is open as long as `self` is.
            unsafe { WaitForSingleObject(**p, 0) } == WAIT_OBJECT_0,
        )
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: COM is initialized on this thread, the one that created the client.
        let _ = unsafe { self.audio.Stop() };
    }
}

/// The processes to capture, each with the loopback mode to capture it in.
fn jobs(target: &CaptureTarget) -> Result<Vec<(u32, PROCESS_LOOPBACK_MODE)>, CaptureError> {
    let own = std::process::id();
    let jobs: Vec<_> = match target {
        CaptureTarget::Apps(_) => {
            let apps = loopback::apps(&sessions()?, own);
            selected(&apps, target, own)
                .into_iter()
                .map(|pid| (pid, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE))
                .collect()
        }
        // Windows excludes one process tree at most, so Discord stays in.
        CaptureTarget::EverythingExcept(_) => {
            vec![(own, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE)]
        }
        // `capture::open` sends devices to `device`.
        CaptureTarget::Device(_) => return Err(CaptureError::Unsupported),
    };
    if jobs.is_empty() {
        return Err(CaptureError::Backend(
            "no app that plays audio matches, and apps that start later are not followed".into(),
        ));
    }
    if jobs.len() > MAX_CLIENTS {
        return Err(CaptureError::Backend(format!(
            "shortcut: at most {MAX_CLIENTS} apps at once, because one thread waits on one event each; give each its own thread to go past WaitForMultipleObjects' limit"
        )));
    }
    Ok(jobs)
}

/// Drains `clients` into `ring` until `stop` is set or every client has ended.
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
            packet.clear();
            let drained = client.drain(&mut packet);
            mixer.push(i, &packet, now);
            // A failed read ends the client for good, as does the exit of its process, once
            // everything it said has been read.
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
    let _com = Com::init()?;
    let _boost = Boost::new();
    let mut clients = Vec::new();
    let mut failure = None;
    for (pid, mode) in jobs(target)? {
        match Client::start(pid, mode) {
            Ok(client) => clients.push(client),
            // An app that quit since it was listed costs only itself.
            Err(e) => failure = Some(e),
        }
    }
    if clients.is_empty() {
        return Err(failure.unwrap_or(CaptureError::Backend("no capture started".into())));
    }
    let _ = ready.send(Ok(()));
    capture(&mut clients, &mut ring, dropped, stop);
    Ok(())
}

pub struct Handle {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    /// False once the capture thread has ended: every captured process exited, or its audio failed.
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
    fn a_device_target_is_not_this_modules_to_open() {
        assert!(matches!(
            jobs(&CaptureTarget::Device(None)),
            Err(CaptureError::Unsupported)
        ));
    }

    #[test]
    fn everything_except_excludes_exactly_our_own_tree() {
        let t = CaptureTarget::EverythingExcept(super::super::default_exclusions());
        assert_eq!(
            jobs(&t).unwrap(),
            [(
                std::process::id(),
                PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
            )]
        );
    }

    /// Tests that capture a real tone through the real audio engine. They are audible and need a
    /// Windows build that supports process loopback, so friends run them, not CI:
    ///
    /// ```text
    /// cargo test -p mosh-audio --lib capture::windows::live -- --ignored --test-threads=1 --nocapture
    /// ```
    ///
    /// Each test plays 440 Hz, and 660 Hz for a second player, from `powershell.exe`
    /// (`System.Media.SoundPlayer`) on the default output for about 10 s, so turn the volume
    /// down first. A Discord screen share with audio would carry the tone to the call, and
    /// nothing detects that on Windows, so stop the share first. A test prints how much audio
    /// it got, and the pitch and level of each tone it heard, and fails unless every pitch is right.
    mod live {
        use super::super::super::{AppMatch, CaptureTarget, open};
        use super::super::list_apps;
        use super::super::{
            CLSCTX_ALL, CoCreateInstance, Com, IMMDeviceEnumerator, IUnknown, MMDeviceEnumerator,
            eMultimedia, eRender,
        };
        use crate::codec::testutil::{left, peak};
        use std::process::{Child, Command};
        use std::time::{Duration, Instant};

        /// 10 s of a sine, 16-bit stereo at 48 kHz.
        fn tone_wav(hz: f64) -> Vec<u8> {
            let frames = 48_000u32 * 10;
            let data_len = frames * 4;
            let mut wav = Vec::new();
            wav.extend(b"RIFF");
            wav.extend((36 + data_len).to_le_bytes());
            wav.extend(b"WAVEfmt ");
            wav.extend(16u32.to_le_bytes());
            wav.extend([1, 0, 2, 0]); // PCM, stereo
            wav.extend(48_000u32.to_le_bytes());
            wav.extend((48_000u32 * 4).to_le_bytes());
            wav.extend([4, 0, 16, 0]);
            wav.extend(b"data");
            wav.extend(data_len.to_le_bytes());
            for i in 0..frames {
                let s = ((f64::from(i) * hz * std::f64::consts::TAU / 48_000.0).sin()
                    * 0.5
                    * 32_767.0) as i16;
                wav.extend(s.to_le_bytes());
                wav.extend(s.to_le_bytes());
            }
            wav
        }

        /// One PowerShell per tone, all killed when the test ends or fails.
        struct Players(Vec<Child>);

        impl Players {
            fn start(tones: &[f64]) -> Self {
                let mut players = Players(Vec::new());
                for hz in tones {
                    let path = std::env::temp_dir().join(format!("audiomosh-p10-{hz}.wav"));
                    std::fs::write(&path, tone_wav(*hz)).unwrap();
                    let script = format!(
                        "(New-Object System.Media.SoundPlayer '{}').PlaySync()",
                        path.display().to_string().replace('\'', "''")
                    );
                    players.0.push(
                        Command::new("powershell")
                            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                            .spawn()
                            .expect("powershell"),
                    );
                }
                let end = Instant::now() + Duration::from_secs(15);
                loop {
                    let apps = list_apps().unwrap();
                    let sessions = apps
                        .iter()
                        .filter(|a| a.binary.as_deref() == Some("powershell"))
                        .count();
                    println!("{sessions} powershell sessions among {apps:?}");
                    if sessions >= tones.len() {
                        return players;
                    }
                    assert!(
                        Instant::now() < end,
                        "powershell never played a sound ({:?})",
                        players
                            .0
                            .iter_mut()
                            .map(|p| p.try_wait())
                            .collect::<Vec<_>>()
                    );
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        }

        impl Drop for Players {
            fn drop(&mut self) {
                for p in &mut self.0 {
                    let _ = p.kill();
                    let _ = p.wait();
                }
            }
        }

        /// Plays `tones`, captures `target` for 3 s, and returns the pitch and level heard near each tone.
        fn hear(target: CaptureTarget, tones: &[f64]) -> Vec<(f64, f64)> {
            let _players = Players::start(tones);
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
            let heard: Vec<_> = tones
                .iter()
                .map(|hz| peak(&mono, 48_000.0, hz - 4.0, hz + 4.0))
                .collect();
            for (tone, (hz, amp)) in tones.iter().zip(&heard) {
                println!("{tone} Hz tone: heard {hz:.1} Hz at {amp:.3}");
            }
            heard
        }

        fn assert_heard(tones: &[f64], heard: &[(f64, f64)]) {
            for (tone, (hz, amp)) in tones.iter().zip(heard) {
                assert!(
                    (hz - tone).abs() <= 1.0 && *amp > 0.05,
                    "{tone} Hz: {hz} Hz at {amp}"
                );
            }
        }

        fn one_app() {
            let heard = hear(
                CaptureTarget::Apps(vec![AppMatch::Binary("powershell".into())]),
                &[440.0],
            );
            assert_heard(&[440.0], &heard);
        }

        fn everything_except_audiomosh() {
            let heard = hear(CaptureTarget::EverythingExcept(vec![]), &[440.0]);
            assert_heard(&[440.0], &heard);
        }

        /// Two PowerShell processes match one binary, so this captures both and mixes them.
        fn two_apps() {
            let heard = hear(
                CaptureTarget::Apps(vec![AppMatch::Binary("powershell".into())]),
                &[440.0, 660.0],
            );
            assert_heard(&[440.0, 660.0], &heard);
        }

        #[test]
        #[ignore]
        fn captures_one_app_by_its_binary() {
            one_app();
        }

        #[test]
        #[ignore]
        fn captures_everything_except_audiomosh_hears_the_tone() {
            everything_except_audiomosh();
        }

        #[test]
        #[ignore]
        fn mixes_two_apps() {
            two_apps();
        }

        /// TEMPORARY: what the runner has for audio.
        fn diag() -> String {
            let out = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Start-Service Audiosrv; Start-Sleep 2; (Get-Service Audiosrv).Status; \
                     Get-CimInstance Win32_SoundDevice | Format-List Name,Status; \
                     Get-PnpDevice -Class AudioEndpoint | Format-List FriendlyName,Status",
                ])
                .output()
                .expect("powershell");
            let endpoint = std::thread::spawn(|| {
                let _com = Com::init().unwrap();
                // SAFETY: COM is initialized on this thread, and the call is on an interface it returned.
                unsafe {
                    let e: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL)
                            .unwrap();
                    format!(
                        "{:?}",
                        e.GetDefaultAudioEndpoint(eRender, eMultimedia)
                            .map(|_| "present")
                    )
                }
            })
            .join();
            format!(
                "{}{}\nendpoint: {endpoint:?}\n",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        }

        /// TEMPORARY, removed before the PR: runs the live tests on the runner and fails with the report.
        #[test]
        fn probe_live() {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut r = diag();
                for (name, f) in [
                    ("one app", one_app as fn()),
                    ("everything except", everything_except_audiomosh as fn()),
                    ("two apps", two_apps as fn()),
                ] {
                    let verdict = match std::panic::catch_unwind(f) {
                        Ok(()) => "ok".to_owned(),
                        Err(e) => e
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                            .unwrap_or_else(|| "panicked".into()),
                    };
                    r += &format!("{name}: {verdict}\n");
                }
                let _ = tx.send(r);
            });
            let r = rx
                .recv_timeout(Duration::from_secs(240))
                .unwrap_or_else(|_| "probe timed out".into());
            panic!("PROBE LIVE\n{r}");
        }
    }
}
