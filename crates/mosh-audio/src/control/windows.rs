//! Windows: players pause and play through the System Media Transport Controls (SMTC), and apps
//! mute through their audio sessions (`ISimpleAudioVolume`).
//!
//! [`smtc`] holds the rules for media sessions: an app's sessions are one player, named by its
//! AUMID. Each SMTC call has a 1 s timeout and finding the sessions gives up after 2 s, so a player
//! that hangs cannot hold the hand-off. A call given up on may still land: the shared rules read
//! the status again.
//!
//! A mute sets every audio session, on every active output device, of the processes the share
//! captures: the shared apps and the processes they started, as process loopback takes them. Its
//! stream ids are pids. Windows keeps an app's mute for its next session, so the hand-off journals
//! it as on Linux. All the unsafe code of Windows control is in this file.

use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, RPC_E_CHANGED_MODE, S_OK,
};
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionEnumerator,
    IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::core::{GUID, IUnknown, Interface, Owned, PWSTR};
use windows_future::{AsyncStatus, IAsyncOperation};

use super::media::{self, Players, Status};
use super::mixer::{self, Mixer};
use super::smtc::{self, Call};
use super::{
    Can, ControlError, MediaAction, Muted, PauseResult, Paused, PlayResult, PlayerRef, PressResult,
    ResumeResult, Support, Target,
};
use crate::capture::{self, AppInfo, AppMatch, CaptureTarget, loopback, selected};
use crate::playing::aumid::Ident;

/// One SMTC call.
const TIMEOUT: Duration = Duration::from_secs(1);
/// Finding the media sessions.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// The event context AudioMosh passes with each mute it sets, so a listener on the session can
/// tell AudioMosh's changes from the user's. AudioMosh itself checks the mute instead.
const CONTEXT: GUID = GUID::from_u128(0x6d6f_7368_6861_6e64_6f66_6600_0000_0001);

fn backend(what: &'static str) -> impl Fn(windows::core::Error) -> ControlError {
    move |e| ControlError::Backend(format!("{what}: {e}"))
}

pub fn support(target: &Target) -> Support {
    Support {
        pause: true,
        mute: matches!(target, Target::Apps(_)),
    }
}

/// Pairs `CoInitializeEx` with `CoUninitialize` on one thread. Declared before any COM or WinRT
/// object, so they are released first.
pub(crate) struct Mta(PhantomData<*const ()>);

impl Mta {
    pub(crate) fn init() -> windows::core::Result<Mta> {
        // SAFETY: no pointers are passed. `Drop` pairs the call on this thread, because `Mta` is
        // not `Send`.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Mta(PhantomData))
    }
}

impl Drop for Mta {
    fn drop(&mut self) {
        // SAFETY: `init` succeeded on this thread.
        unsafe { CoUninitialize() }
    }
}

/// COM on the caller's thread: the multithreaded apartment, or the one the thread is in already.
/// Every call here runs on the caller's thread, so a mute's `record` does too. SMTC calls are
/// waited on by polling, which an STA thread survives, where `.join()` could hang it.
fn apartment() -> Result<Option<Mta>, ControlError> {
    match Mta::init() {
        Ok(mta) => Ok(Some(mta)),
        Err(e) if e.code() == RPC_E_CHANGED_MODE => Ok(None),
        Err(e) => Err(backend("starting COM")(e)),
    }
}

/// The operation's result, or an error once `timeout` passes. An operation given up on is
/// cancelled, but may still have acted.
fn wait<T: windows::core::RuntimeType + 'static>(
    op: IAsyncOperation<T>,
    timeout: Duration,
) -> windows::core::Result<Option<T>> {
    let deadline = Instant::now() + timeout;
    while op.Status()? == AsyncStatus::Started {
        if Instant::now() >= deadline {
            let _ = op.Cancel();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    op.GetResults().map(Some)
}

/// The SMTC session manager.
struct Smtc {
    manager: Manager,
}

impl Smtc {
    fn open() -> Result<Smtc, ControlError> {
        let op = Manager::RequestAsync().map_err(backend("media controls"))?;
        let manager = wait(op, CONNECT_TIMEOUT)
            .map_err(backend("media controls"))?
            .ok_or(ControlError::Timeout)?;
        Ok(Smtc { manager })
    }

    /// Every media session with its AUMID. A session that does not say which app it is cannot be
    /// told to be the share's, and is left out.
    fn sessions(&self) -> Result<Vec<(String, Session)>, ControlError> {
        let list = self
            .manager
            .GetSessions()
            .map_err(backend("media controls"))?;
        let count = list.Size().map_err(backend("media controls"))?;
        Ok((0..count)
            .filter_map(|i| {
                let session = list.GetAt(i).ok()?;
                let id = session.SourceAppUserModelId().ok()?.to_string_lossy();
                (!id.trim().is_empty()).then_some((id, session))
            })
            .collect())
    }

    /// The sessions of the app with this AUMID, with how each plays.
    fn of(&self, name: &str) -> Vec<(Session, Option<Status>)> {
        self.sessions()
            .unwrap_or_default()
            .into_iter()
            .filter(|(id, _)| id == name)
            .map(|(_, s)| {
                let status = status(&s);
                (s, status)
            })
            .collect()
    }

    /// The share's players among the sessions there are now.
    fn players(&self, target: &Target) -> Result<Vec<PlayerRef>, ControlError> {
        let procs = match target {
            Target::Apps(ms) => idents(ms),
            Target::Everything { except } => idents(except),
        };
        let own = ident(std::process::id(), own_binary());
        let aumids: Vec<String> = self.sessions()?.into_iter().map(|(id, _)| id).collect();
        Ok(smtc::players(target, &aumids, &procs, &own))
    }
}

/// How the session plays. A session that is opening or changing tracks has not said.
fn status(s: &Session) -> Option<Status> {
    match s.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? {
        PlaybackStatus::Playing => Some(Status::Playing),
        PlaybackStatus::Paused => Some(Status::Paused),
        PlaybackStatus::Stopped | PlaybackStatus::Closed => Some(Status::Stopped),
        _ => None,
    }
}

fn allows(s: &Session, call: Call) -> bool {
    let Ok(c) = s.GetPlaybackInfo().and_then(|i| i.Controls()) else {
        return false;
    };
    match call {
        Call::Pause => c.IsPauseEnabled(),
        Call::Play => c.IsPlayEnabled(),
        Call::PlayPause => c.IsPlayPauseToggleEnabled(),
        Call::Next => c.IsNextEnabled(),
        Call::Previous => c.IsPreviousEnabled(),
    }
    .unwrap_or(false)
}

fn send(s: &Session, call: Call) -> Result<(), ControlError> {
    let op = match call {
        Call::Pause => s.TryPauseAsync(),
        Call::Play => s.TryPlayAsync(),
        Call::PlayPause => s.TryTogglePlayPauseAsync(),
        Call::Next => s.TrySkipNextAsync(),
        Call::Previous => s.TrySkipPreviousAsync(),
    }
    .map_err(backend("media controls"))?;
    match wait(op, TIMEOUT).map_err(backend("media controls"))? {
        Some(true) => Ok(()),
        Some(false) => Err(ControlError::Backend(format!(
            "the player refused {call:?}"
        ))),
        None => Err(ControlError::Timeout),
    }
}

impl Players for Smtc {
    fn owner(&self, name: &str) -> Option<String> {
        (!self.of(name).is_empty()).then(|| name.to_owned())
    }

    fn status(&self, name: &str) -> Option<Status> {
        let states: Vec<_> = self.of(name).into_iter().map(|(_, s)| s).collect();
        smtc::status_of(&states)
    }

    fn can(&self, name: &str, property: &str) -> bool {
        let Some(call) = Call::of_property(property) else {
            return false;
        };
        let sessions = self.of(name);
        let states: Vec<_> = sessions.iter().map(|(_, s)| *s).collect();
        smtc::acts_on(call, &states)
            .into_iter()
            .any(|i| allows(&sessions[i].0, call))
    }

    fn call(&self, name: &str, method: &str) -> Result<(), ControlError> {
        let call = Call::of_method(method)
            .ok_or_else(|| ControlError::Backend(format!("no call {method}")))?;
        let sessions = self.of(name);
        let states: Vec<_> = sessions.iter().map(|(_, s)| *s).collect();
        let picked = smtc::acts_on(call, &states);
        if picked.is_empty() {
            return Err(ControlError::Backend(format!("no session to {call:?}")));
        }
        // Each one is asked, so one that fails does not leave the rest as they were.
        let results: Vec<_> = picked
            .iter()
            .map(|&i| (i, send(&sessions[i].0, call)))
            .collect();
        if call == Call::Pause && results.iter().any(|(_, r)| r.is_err()) {
            // A pause that timed out may still have landed. If every session reads paused now,
            // the pause worked and the shared rules record it.
            if picked
                .iter()
                .all(|&i| status(&sessions[i].0) == Some(Status::Paused))
            {
                return Ok(());
            }
            // Else the app plays on, the pause fails, and nothing would record the sessions that
            // did pause: play them again rather than leave them paused for good.
            for (i, _) in results.iter().filter(|(_, r)| r.is_ok()) {
                let _ = send(&sessions[*i].0, Call::Play);
            }
        }
        results.into_iter().try_for_each(|(_, r)| r)
    }
}

pub fn pause(target: &Target) -> Result<PauseResult, ControlError> {
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    let players = smtc.players(target)?;
    Ok(media::pause(&smtc, &players))
}

pub fn play(target: &Target) -> Result<PlayResult, ControlError> {
    if !matches!(target, Target::Apps(_)) {
        return Ok(PlayResult::Nothing);
    }
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    let players = smtc.players(target)?;
    Ok(media::play(&smtc, &players))
}

pub fn can(target: &Target) -> Result<Can, ControlError> {
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    let players = smtc.players(target)?;
    Ok(media::can(&smtc, &players))
}

pub fn press(target: &Target, action: MediaAction) -> Result<PressResult, ControlError> {
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    let players = smtc.players(target)?;
    media::press(&smtc, &players, action)
}

pub fn resume(paused: &Paused) -> Result<ResumeResult, ControlError> {
    let _com = apartment()?;
    Ok(media::resume(&Smtc::open()?, paused))
}

pub fn check_paused(paused: &mut Paused) -> Result<bool, ControlError> {
    let _com = apartment()?;
    Ok(media::check(&Smtc::open()?, paused))
}

/// One app audio session, as the mixer needs it.
struct Entry {
    /// [`loopback::session_id`] of the session's instance identifier.
    id: u32,
    pid: u32,
    name: String,
    muted: bool,
    volume: ISimpleAudioVolume,
}

/// The app audio sessions of every active output device. System sounds and expired sessions are
/// left out, and so is a session that cannot be read. A device that cannot be read fails the
/// whole list, so an unmute never reports done while a device kept the app muted.
fn audio_sessions() -> Result<Vec<Entry>, ControlError> {
    // SAFETY: COM is initialized on this thread (`apartment`), and each method is called on an
    // interface it returned.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL)
                .map_err(backend("creating the device enumerator"))?;
        let devices = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(backend("listing the output devices"))?;
        let count = devices
            .GetCount()
            .map_err(backend("counting the output devices"))?;
        let mut out = Vec::new();
        for d in 0..count {
            let read = backend("reading an output device's sessions");
            let device = devices.Item(d).map_err(&read)?;
            let manager: IAudioSessionManager2 =
                device.Activate(CLSCTX_ALL, None).map_err(&read)?;
            let list = manager.GetSessionEnumerator().map_err(&read)?;
            for i in 0..list.GetCount().map_err(&read)? {
                out.extend(entry(&list, i));
            }
        }
        Ok(out)
    }
}

fn entry(list: &IAudioSessionEnumerator, i: i32) -> Option<Entry> {
    // SAFETY: COM is initialized on this thread, `list` is a live enumerator, and each method is
    // called on an interface it returned. GetDisplayName's string is ours to free.
    unsafe {
        let control = list.GetSession(i).ok()?;
        if control.GetState().ok()? == AudioSessionStateExpired {
            return None;
        }
        let control2: IAudioSessionControl2 = control.cast().ok()?;
        if control2.IsSystemSoundsSession() == S_OK {
            return None;
        }
        let volume: ISimpleAudioVolume = control.cast().ok()?;
        let instance = capture::windows::take_string(control2.GetSessionInstanceIdentifier().ok()?);
        Some(Entry {
            id: loopback::session_id(&instance),
            pid: control2.GetProcessId().ok()?,
            name: capture::windows::take_string(control.GetDisplayName().ok()?),
            muted: volume.GetMute().ok()?.as_bool(),
            volume,
        })
    }
}

/// The audio sessions, read once per `streams` and kept for the `set_mute` that follows.
#[derive(Default)]
struct Audio {
    entries: RefCell<Vec<Entry>>,
}

impl Mixer for Audio {
    /// One stream per audio session, named as the capture names its process. An app has one
    /// session per output device it plays on, and each is muted or not on its own.
    fn streams(&self) -> Result<Vec<(AppInfo, bool)>, ControlError> {
        let entries = audio_sessions()?;
        let own = std::process::id();
        let mut paths = HashMap::new();
        let streams = entries
            .iter()
            .filter_map(|e| {
                let exe = paths
                    .entry(e.pid)
                    .or_insert_with(|| capture::windows::image_path(e.pid))
                    .clone();
                let session = loopback::Session {
                    pid: e.pid,
                    display_name: e.name.clone(),
                    exe,
                };
                let mut info = loopback::apps(std::slice::from_ref(&session), own).pop()?;
                info.node = e.id;
                Some((info, e.muted))
            })
            .collect();
        *self.entries.borrow_mut() = entries;
        Ok(streams)
    }

    fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError> {
        let entries = self.entries.borrow();
        let mut failed = None;
        for &(id, mute) in changes {
            for e in entries.iter().filter(|e| e.id == id && e.muted != mute) {
                // SAFETY: `volume` is a live interface from this thread's COM, and `CONTEXT`
                // outlives the call.
                if let Err(err) = unsafe { e.volume.SetMute(mute, &CONTEXT) } {
                    failed.get_or_insert(backend("setting an app's mute")(err));
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// The sessions of the shared apps' processes and of those they started, as the capture
    /// hears them, and the sessions this mute holds: a session's id is never reused, so a game
    /// whose launcher quit is still unmuted.
    fn pick(&self, streams: &[AppInfo], apps: &[AppMatch], ours: &[u32], own_pid: u32) -> Vec<u32> {
        let picked = selected(streams, &CaptureTarget::Apps(apps.to_vec()), own_pid);
        let mut pids: Vec<u32> = streams
            .iter()
            .filter(|s| picked.contains(&s.node))
            .filter_map(|s| s.pid)
            .collect();
        if let Ok(parents) = capture::windows::parents() {
            let roots = loopback::roots(&pids, &parents, own_pid);
            let all: Vec<u32> = streams.iter().filter_map(|s| s.pid).collect();
            pids = loopback::in_trees(&all, &roots, &parents, own_pid);
        }
        loopback::sessions_in(streams, &pids, ours)
    }
}

pub fn mute(
    target: &Target,
    record: &mut dyn FnMut(&Muted) -> bool,
) -> Result<Muted, ControlError> {
    match target {
        Target::Apps(matches) => {
            let _com = apartment()?;
            mixer::mute(&Audio::default(), matches, std::process::id(), record)
        }
        Target::Everything { .. } => Err(ControlError::Unsupported),
    }
}

pub fn check_muted(muted: &mut Muted) -> Result<bool, ControlError> {
    let _com = apartment()?;
    mixer::check(&Audio::default(), muted, std::process::id())
}

pub fn unmute(muted: &Muted) -> Result<usize, ControlError> {
    let _com = apartment()?;
    mixer::unmute(&Audio::default(), muted, std::process::id())
}

/// The processes of the apps `ms` picks among those that play.
pub(crate) fn idents(ms: &[AppMatch]) -> Vec<Ident> {
    capture::list_apps()
        .unwrap_or_default()
        .iter()
        .filter(|a| ms.iter().any(|m| m.matches(a)))
        .filter_map(|a| Some(ident(a.pid?, a.binary.clone())))
        .collect()
}

pub(crate) fn ident(pid: u32, binary: Option<String>) -> Ident {
    Ident {
        binary,
        packaged: packaged_id(pid),
    }
}

pub(crate) fn own_binary() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.file_stem()?.to_str()?.to_owned())
}

/// The AUMID of a packaged app's process, or `None` for any other process.
fn packaged_id(pid: u32) -> Option<String> {
    // SAFETY: the handle is ours and `Owned` closes it. `buf` holds `len` u16s, and the call
    // writes at most that many and sets `len` to the count, its NUL included.
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let err = GetApplicationUserModelId(*process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        if err == ERROR_INSUFFICIENT_BUFFER || err != ERROR_SUCCESS {
            return None;
        }
        let chars = buf.get(..(len as usize).saturating_sub(1))?;
        Some(String::from_utf16_lossy(chars))
    }
}

#[cfg(test)]
mod tests {
    /// Run on Windows only, by a tester who checked that no screen share with audio is live:
    /// `$env:MOSH_TEST_TONE=1; cargo test -p mosh-audio --lib control::windows::tests::live -- --ignored --test-threads=1 --nocapture`
    mod live {
        use super::super::*;
        use crate::capture::{CaptureTarget, open};
        use crate::codec::testutil::{left, peak, sine_stereo, wav};
        use std::process::{Child, Command};

        fn quoted(s: &str) -> String {
            format!("'{}'", s.replace('\'', "''"))
        }

        /// A tone file, played by a PowerShell child for 30 s. `None` without `MOSH_TEST_TONE`.
        fn powershell(hz: f64, script: impl Fn(&str) -> String) -> Option<Child> {
            if std::env::var_os("MOSH_TEST_TONE").is_none() {
                println!("skipped: set MOSH_TEST_TONE=1 to play the test tones");
                return None;
            }
            let path = std::env::temp_dir().join(format!("audiomosh-control-{hz}.wav"));
            let tone = sine_stereo(hz, 48_000.0, 0.5, 0, 48_000 * 30);
            std::fs::write(&path, wav(48_000, &tone)).unwrap();
            let script = script(&path.display().to_string());
            let child = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .spawn()
                .expect("powershell");
            Some(child)
        }

        struct Kill(Child);

        impl Drop for Kill {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        /// Unmutes on the way out, so a failed test leaves PowerShell's mute as it was: Windows
        /// would give it to PowerShell's next session.
        struct Unmute(Muted);

        impl Drop for Unmute {
            fn drop(&mut self) {
                let _ = unmute(&self.0);
            }
        }

        fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
            let end = Instant::now() + Duration::from_secs(15);
            loop {
                if let Some(v) = f() {
                    return v;
                }
                assert!(Instant::now() < end, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }

        /// The stream ids of a process's audio sessions.
        fn ids_of(pid: u32) -> Vec<u32> {
            let _com = apartment().unwrap();
            audio_sessions()
                .unwrap()
                .iter()
                .filter(|e| e.pid == pid)
                .map(|e| e.id)
                .collect()
        }

        fn mutes_of(pid: u32) -> Vec<bool> {
            let _com = apartment().unwrap();
            audio_sessions()
                .unwrap()
                .iter()
                .filter(|e| e.pid == pid)
                .map(|e| e.muted)
                .collect()
        }

        /// The level of `hz` that process loopback hears from PowerShell over 1.5 s.
        fn heard(hz: f64) -> f64 {
            let target = CaptureTarget::Apps(vec![AppMatch::Binary("powershell".into())]);
            let mut cap = open(target).unwrap();
            let mut all = Vec::new();
            let end = Instant::now() + Duration::from_secs(5);
            while all.len() < 48_000 * 3 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
                cap.read(&mut all);
            }
            assert!(all.len() >= 48_000 * 3, "only {} samples", all.len());
            peak(
                &left(&all[48_000..48_000 * 3]),
                48_000.0,
                hz - 4.0,
                hz + 4.0,
            )
            .1
        }

        #[test]
        #[ignore = "plays a tone aloud: check no screen share with audio is live, then run with MOSH_TEST_TONE=1 and -- --ignored --test-threads=1"]
        fn mutes_and_unmutes_the_sessions_of_a_shared_app() {
            let sound_player = |path: &str| {
                format!(
                    "(New-Object System.Media.SoundPlayer {}).PlaySync()",
                    quoted(path)
                )
            };
            let Some(child) = powershell(440.0, sound_player) else {
                return;
            };
            let child = Kill(child);
            let pid = child.0.id();
            until("PowerShell's audio session", || {
                (!mutes_of(pid).is_empty()).then_some(())
            });
            println!(
                "unmuted, process loopback hears 440 Hz at {:.3}",
                heard(440.0)
            );
            let target = Target::Apps(vec![AppMatch::Binary("powershell".into())]);
            let mut recorded = None;
            let muted = mute(&target, &mut |m| {
                recorded = Some(m.clone());
                true
            })
            .unwrap();
            let guard = Unmute(muted.clone());
            assert_eq!(recorded.as_ref(), Some(&muted), "recorded before it muted");
            let ids = ids_of(pid);
            assert!(
                !ids.is_empty() && ids.iter().all(|id| muted.ours.contains(id)),
                "{muted:?} lacks the sessions {ids:?} of {pid}"
            );
            assert!(mutes_of(pid).iter().all(|&m| m), "every session is muted");
            // Process loopback hears a muted session as silence, and the capture sends nothing
            // for a tree whose sessions are all muted, so friends hear the mute as on Linux.
            let quiet = heard(440.0);
            println!("muted, process loopback hears 440 Hz at {quiet:.3}");
            assert!(quiet < 0.001, "friends still hear the muted app at {quiet}");
            let mut held = muted.clone();
            assert!(check_muted(&mut held).unwrap(), "no one unmuted it");
            assert!(
                unmute(&muted).unwrap() >= 1,
                "the app still has its session"
            );
            assert!(
                mutes_of(pid).iter().all(|&m| !m),
                "every session is unmuted"
            );
            drop(guard);
            // Refused for a share of everything, and nothing changes.
            let everything = Target::Everything { except: vec![] };
            assert!(matches!(
                mute(&everything, &mut |_| true),
                Err(ControlError::Unsupported)
            ));
        }

        #[test]
        #[ignore = "plays a tone aloud: check no screen share with audio is live, then run with MOSH_TEST_TONE=1 and -- --ignored --test-threads=1"]
        fn pauses_resumes_and_plays_a_media_session() {
            // Windows PowerShell 5.1 loads WinRT types; its MediaPlayer opens a media session.
            let media_player = |path: &str| {
                format!(
                    "$null = [Windows.Media.Playback.MediaPlayer,Windows.Media,ContentType=WindowsRuntime]; \
                     $null = [Windows.Media.Core.MediaSource,Windows.Media,ContentType=WindowsRuntime]; \
                     $p = New-Object Windows.Media.Playback.MediaPlayer; \
                     $p.Source = [Windows.Media.Core.MediaSource]::CreateFromUri([Uri]{}); \
                     $p.Play(); Start-Sleep -Seconds 30",
                    quoted(&format!("file:///{}", path.replace('\\', "/")))
                )
            };
            let Some(child) = powershell(330.0, media_player) else {
                return;
            };
            let _child = Kill(child);
            let _com = apartment().unwrap();
            let smtc = Smtc::open().unwrap();
            let name = until("PowerShell's media session", || {
                let ids: Vec<String> = smtc
                    .sessions()
                    .ok()?
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                println!("media sessions: {ids:?}");
                ids.into_iter()
                    .find(|id| id.to_ascii_lowercase().contains("powershell"))
            });
            let target = Target::Apps(vec![AppMatch::Binary("powershell".into())]);
            println!(
                "a share of powershell matches {:?}",
                smtc.players(&target).unwrap()
            );
            let status = |want| {
                until(&format!("{want:?}"), || {
                    (smtc.status(&name) == Some(want)).then_some(())
                })
            };
            status(Status::Playing);
            let player = [PlayerRef {
                name: name.clone(),
                owner: name.clone(),
            }];
            let PauseResult::Paused(paused) = media::pause(&smtc, &player) else {
                panic!("not paused");
            };
            status(Status::Paused);
            let mut held = paused.clone();
            assert!(media::check(&smtc, &mut held), "still paused, still ours");
            assert_eq!(media::resume(&smtc, &paused), ResumeResult::Resumed);
            status(Status::Playing);
            // Paused by hand, then picked: the pick plays it.
            smtc.call(&name, "Pause").unwrap();
            status(Status::Paused);
            assert_eq!(media::play(&smtc, &player), PlayResult::Played);
            status(Status::Playing);
            assert_eq!(media::play(&smtc, &player), PlayResult::Nothing, "it plays");
            // The room's Play/Pause, as `control::press` runs it.
            assert!(media::can(&smtc, &player).play_pause);
            let key = crate::control::MediaAction::PlayPause;
            assert_eq!(
                media::press(&smtc, &player, key).unwrap(),
                crate::control::PressResult::Done
            );
            status(Status::Paused);
            media::press(&smtc, &player, key).unwrap();
            status(Status::Playing);
        }
    }
}
