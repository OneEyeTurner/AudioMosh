//! Windows: players pause and play through the System Media Transport Controls (SMTC), and apps
//! mute through their audio sessions (`ISimpleAudioVolume`).
//!
//! [`smtc`] holds the rules for media sessions: an app's sessions are one player, named by its
//! AUMID, and a play goes to the sessions AudioMosh paused, which [`OURS`] keeps. Each SMTC call
//! has a 1 s timeout and finding the sessions gives up after 2 s, so a player that hangs cannot
//! hold the hand-off. A call given up on may still land: the shared rules read the status again.
//!
//! A mute sets every audio session, on every active output device, of the processes the share
//! captures: the shared apps and the processes they started, as process loopback takes them. Its
//! stream ids are audio sessions, by a hash of the session's instance identifier. Windows keeps an
//! app's mute for its next session, so the hand-off journals it as on Linux. All the unsafe code of
//! Windows control is in this file.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Once;
use std::time::Duration;

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_OK};
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionEnumerator,
    IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::Storage::Packaging::Appx::{GetApplicationUserModelId, GetPackageFamilyName};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoIncrementMTAUsage};
use windows::core::{GUID, IUnknown, Interface};

use super::media::{self, Status};
use super::mixer::{self, Listing, Mixer};
use super::smtc::{self, Call};
use super::{
    Can, ControlError, MediaAction, Muted, PauseResult, Paused, PlayResult, PlayerRef, PressResult,
    ResumeResult, Support, Target, Unmuted,
};
use crate::capture::windows::PackageString;
use crate::capture::{self, AppInfo, AppMatch, CaptureTarget, loopback, selected};
use crate::log;
use crate::playing;
use crate::playing::aumid::{self, Ident, Package};
use crate::winrt::{Mta, wait};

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

/// COM on the caller's thread: the multithreaded apartment, or the one the thread is in already.
/// Every call here runs on the caller's thread, so a mute's `record` does too. SMTC calls are
/// waited on by polling, which an STA thread survives, where `.join()` could hang it.
fn apartment() -> Result<Option<Mta>, ControlError> {
    // The sessions in `OURS` outlive the call that found them, so the multithreaded apartment
    // must outlive it too.
    static KEEP_MTA: Once = Once::new();
    KEEP_MTA.call_once(|| {
        // SAFETY: no pointers are passed, and the usage it adds is never given back.
        let _ = unsafe { CoIncrementMTAUsage() };
    });
    match Mta::init() {
        Ok(mta) => Ok(Some(mta)),
        Err(e) if e.code() == RPC_E_CHANGED_MODE => Ok(None),
        Err(e) => Err(backend("starting COM")(e)),
    }
}

/// The sessions AudioMosh paused, for the life of the process: each call opens its own [`Smtc`].
static OURS: smtc::Ours<Session> = smtc::Ours::new();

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

    /// The share's players among the sessions there are now.
    fn players(&self, target: &Target) -> Result<Vec<PlayerRef>, ControlError> {
        let mut procs = match target {
            Target::Apps(ms) => idents(ms),
            Target::Everything { except } => idents(except),
        };
        let own = own_ident();
        let aumids: Vec<String> = self.sessions()?.into_iter().map(|(id, _)| id).collect();
        let players = smtc::players(target, &aumids, &procs, &own);
        if let Target::Everything { .. } = target {
            procs.push(own);
        }
        playing::windows::log_sessions(target, aumids.into_iter(), &procs);
        Ok(players)
    }

    /// The sessions as players for the shared rules.
    fn apps(&self) -> smtc::Apps<'_, Smtc> {
        smtc::Apps {
            list: self,
            ours: &OURS,
        }
    }
}

impl smtc::Sessions for Smtc {
    type Session = Session;

    fn of(&self, aumid: &str) -> Result<Vec<Session>, ControlError> {
        let sessions = self.sessions()?.into_iter();
        Ok(sessions
            .filter(|(id, _)| id == aumid)
            .map(|(_, s)| s)
            .collect())
    }
}

impl smtc::MediaSession for Session {
    fn status(&self) -> Option<Status> {
        match self.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? {
            PlaybackStatus::Playing => Some(Status::Playing),
            PlaybackStatus::Paused => Some(Status::Paused),
            PlaybackStatus::Stopped | PlaybackStatus::Closed => Some(Status::Stopped),
            _ => None,
        }
    }

    fn allows(&self, call: Call) -> bool {
        let Ok(c) = self.GetPlaybackInfo().and_then(|i| i.Controls()) else {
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

    fn send(&self, call: Call) -> Result<(), ControlError> {
        let op = match call {
            Call::Pause => self.TryPauseAsync(),
            Call::Play => self.TryPlayAsync(),
            Call::PlayPause => self.TryTogglePlayPauseAsync(),
            Call::Next => self.TrySkipNextAsync(),
            Call::Previous => self.TrySkipPreviousAsync(),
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
}

pub fn pause(target: &Target) -> Result<PauseResult, ControlError> {
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    let players = smtc.players(target)?;
    Ok(media::pause(&smtc.apps(), &players))
}

pub fn play(target: &Target) -> Result<PlayResult, ControlError> {
    if !matches!(target, Target::Apps(_)) {
        return Ok(PlayResult::Nothing);
    }
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    let players = smtc.players(target)?;
    Ok(media::play(&smtc.apps(), &players))
}

pub fn can(target: &Target) -> Result<Can, ControlError> {
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    let players = smtc.players(target)?;
    Ok(media::can(&smtc.apps(), &players))
}

pub fn press(target: &Target, action: MediaAction) -> Result<PressResult, ControlError> {
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    let players = smtc.players(target)?;
    media::press(&smtc.apps(), &players, action)
}

pub fn resume(paused: &Paused) -> Result<ResumeResult, ControlError> {
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    Ok(media::resume(&smtc.apps(), paused))
}

pub fn check_paused(paused: &mut Paused) -> Result<bool, ControlError> {
    let _com = apartment()?;
    let smtc = Smtc::open()?;
    Ok(media::check(&smtc.apps(), paused))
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

/// The app audio sessions of every active output device that can be read, and why the first one
/// that cannot was left out. System sounds and expired sessions are left out, and so is a session
/// that cannot be read. A device left out keeps its error, so an unmute still reaches the other
/// devices but never reports done while that device may hold the app muted. It fails only when
/// the devices cannot be listed.
fn audio_sessions() -> Result<(Vec<Entry>, Option<ControlError>), ControlError> {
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
        let read = |d| -> windows::core::Result<Vec<Entry>> {
            let manager: IAudioSessionManager2 = devices.Item(d)?.Activate(CLSCTX_ALL, None)?;
            let list = manager.GetSessionEnumerator()?;
            Ok((0..list.GetCount()?)
                .filter_map(|i| entry(&list, i))
                .collect())
        };
        let (out, unread) = mixer::gather((0..count).map(read));
        let unread = unread.map(backend("reading an output device's sessions"));
        Ok((out, unread))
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
    fn streams(&self) -> Listing {
        let (entries, unread) = audio_sessions().unwrap_or_else(|e| (Vec::new(), Some(e)));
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
                    package_name: capture::windows::package_name(e.pid),
                };
                let mut info = loopback::apps(std::slice::from_ref(&session), own).pop()?;
                info.node = e.id;
                Some((info, e.muted))
            })
            .collect();
        *self.entries.borrow_mut() = entries;
        Listing { streams, unread }
    }

    fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError> {
        let entries = self.entries.borrow();
        let mut failed = None;
        for &(id, mute) in changes {
            for e in entries.iter().filter(|e| e.id == id && e.muted != mute) {
                // SAFETY: `volume` is a live interface from this thread's COM, and `CONTEXT`
                // outlives the call.
                if let Err(err) = unsafe { e.volume.SetMute(mute, &CONTEXT) } {
                    failed.get_or_insert_with(|| backend("setting an app's mute")(err));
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

pub fn unmute(muted: &Muted) -> Result<Unmuted, ControlError> {
    let _com = apartment()?;
    mixer::unmute(&Audio::default(), muted, std::process::id())
}

/// The processes of the apps `ms` picks: those that play, and those `ms` names that run.
pub(crate) fn idents(ms: &[AppMatch]) -> Vec<Ident> {
    let playing = capture::list_apps();
    log::changed("capture", "apps", || match &playing {
        Ok(apps) => {
            let apps: BTreeSet<&str> = apps.iter().filter_map(|a| a.binary.as_deref()).collect();
            format!("apps with sound: {}", Vec::from_iter(apps).join(", "))
        }
        Err(e) => format!("the apps with sound did not list: {e}"),
    });
    let playing = playing.unwrap_or_default();
    let procs = capture::windows::processes();
    if let Err(e) = &procs {
        log::changed("capture", "processes", || {
            format!("the process list did not read: {e}")
        });
    }
    let procs = procs.unwrap_or_default();
    aumid::idents(&playing, ms, &procs, std::process::id(), package)
}

/// AudioMosh's own process.
pub(crate) fn own_ident() -> Ident {
    let own = package(std::process::id());
    let exe = std::env::current_exe().ok();
    let stem = exe.as_deref().and_then(|e| e.file_stem()?.to_str());
    Ident {
        binary: stem.map(str::to_owned),
        packaged: own.aumid,
        families: own.family.into_iter().collect(),
    }
}

/// The package of process `pid`: nothing for an unpackaged process or one that cannot be opened.
fn package(pid: u32) -> Package {
    let calls: [PackageString; 2] = [GetApplicationUserModelId, GetPackageFamilyName];
    let [aumid, family] = capture::windows::package_strings(pid, calls);
    Package { aumid, family }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs in CI: it reads the process list and plays nothing.
    #[test]
    fn the_process_list_holds_this_test_and_its_packages_agree() {
        let own = std::process::id();
        let procs = capture::windows::processes().unwrap();
        let me = procs.iter().find(|p| p.pid == own).expect("this process");
        let exe = std::env::current_exe().unwrap();
        let stem = exe.file_stem().unwrap().to_str().unwrap();
        assert!(
            me.binary.eq_ignore_ascii_case(stem),
            "{} is {stem}",
            me.binary
        );
        assert_eq!(
            package(own),
            Package::default(),
            "a test is no packaged app"
        );
        assert_eq!(own_ident().families, Vec::<String>::new());
        // Whatever packaged processes this machine runs: an app's AUMID starts with its family.
        let packaged = procs.iter().map(|p| package(p.pid));
        let families: Vec<Package> = packaged.filter(|p| p.family.is_some()).collect();
        for p in &families {
            let family = p.family.as_deref().unwrap();
            assert!(family.contains('_'), "{family}");
            if let Some(id) = &p.aumid {
                assert_eq!(id.split_once('!').map(|(f, _)| f), Some(family), "{id}");
            }
        }
        assert_eq!(capture::windows::package_name(own), None);
        for p in procs.iter().filter(|p| package(p.pid).family.is_some()) {
            let name = capture::windows::package_name(p.pid);
            println!("{} is of package {name:?}", p.binary);
            assert_ne!(name.as_deref(), Some(""));
        }
        let apps = families.iter().filter(|p| p.aumid.is_some()).count();
        println!(
            "{} packaged processes, {apps} with an AUMID",
            families.len()
        );
    }

    /// Run on Windows only, by a tester who checked that no screen share with audio is live:
    /// `$env:MOSH_TEST_TONE=1; cargo test -p mosh-audio --lib control::windows::tests::live -- --ignored --test-threads=1 --nocapture`
    mod live {
        use super::super::*;
        use crate::capture::{CaptureTarget, open};
        use crate::codec::testutil::{left, peak, sine_stereo, wav};
        use std::process::{Child, Command};
        use std::time::Instant;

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
                .0
                .iter()
                .filter(|e| e.pid == pid)
                .map(|e| e.id)
                .collect()
        }

        fn mutes_of(pid: u32) -> Vec<bool> {
            let _com = apartment().unwrap();
            audio_sessions()
                .unwrap()
                .0
                .iter()
                .filter(|e| e.pid == pid)
                .map(|e| e.muted)
                .collect()
        }

        /// The level of `hz` that a share of PowerShell sends friends over 1.5 s: process
        /// loopback once the capture has undone the session volume.
        fn friends_hear(hz: f64) -> f64 {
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
            println!("unmuted, friends hear 440 Hz at {:.3}", friends_hear(440.0));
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
            let quiet = friends_hear(440.0);
            println!("muted, friends hear 440 Hz at {quiet:.3}");
            assert!(quiet < 0.001, "friends still hear the muted app at {quiet}");
            let mut held = muted.clone();
            assert!(check_muted(&mut held).unwrap(), "no one unmuted it");
            assert!(
                matches!(unmute(&muted).unwrap(), Unmuted::Whole(n) if n >= 1),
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
            use crate::control::media::Players;
            use crate::control::smtc::{MediaSession, Sessions};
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
            let name = until("PowerShell's media session", || {
                let ids: Vec<String> = on_thread(|apps| apps.list.sessions())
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
                on_thread(|apps| apps.list.players(&target)).unwrap()
            );
            let status = |want| {
                until(&format!("{want:?}"), || {
                    (on_thread(|apps| apps.status(&name)) == Some(want)).then_some(())
                })
            };
            status(Status::Playing);
            let player = [PlayerRef {
                name: name.clone(),
                owner: name.clone(),
            }];
            // The resume plays the session that the pause kept on a thread that has ended.
            let PauseResult::Paused(paused) = on_thread(|apps| media::pause(apps, &player)) else {
                panic!("not paused");
            };
            status(Status::Paused);
            let mut held = paused.clone();
            assert!(
                on_thread(|apps| media::check(apps, &mut held)),
                "still paused, still ours"
            );
            assert_eq!(
                on_thread(|apps| media::resume(apps, &paused)),
                ResumeResult::Resumed
            );
            status(Status::Playing);
            // Paused by hand, so not kept, then picked: the pick plays the first paused session.
            on_thread(|apps| apps.list.of(&name).unwrap()[0].send(Call::Pause)).unwrap();
            status(Status::Paused);
            let play = || on_thread(|apps| media::play(apps, &player));
            assert_eq!(play(), PlayResult::Played);
            status(Status::Playing);
            assert_eq!(play(), PlayResult::Nothing, "it plays");
            // The room's Play/Pause, as `control::press` runs it.
            assert!(on_thread(|apps| media::can(apps, &player)).play_pause);
            let key = crate::control::MediaAction::PlayPause;
            let press = || on_thread(|apps| media::press(apps, &player, key));
            assert_eq!(press().unwrap(), crate::control::PressResult::Done);
            status(Status::Paused);
            press().unwrap();
            status(Status::Playing);
        }

        /// Runs `f` on a thread of its own, with its own COM and SMTC, as the engine runs each
        /// control call on a blocking thread.
        fn on_thread<T: Send>(f: impl FnOnce(&smtc::Apps<'_, Smtc>) -> T + Send) -> T {
            std::thread::scope(|scope| {
                let thread = scope.spawn(|| {
                    let _com = apartment().unwrap();
                    let smtc = Smtc::open().unwrap();
                    f(&smtc.apps())
                });
                thread.join().unwrap()
            })
        }
    }
}
