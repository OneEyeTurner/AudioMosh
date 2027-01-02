//! macOS: Spotify and Music pause and play through AppleScript, and an app share mutes through
//! its process tap.
//!
//! **Pause.** AppleScript reaches only the players `playing::osa::PLAYERS` lists, by bundle id,
//! and has no pid, so a player's owner is the pid of the app that runs under that bundle id: a
//! player that quit and started again is not resumed. The first script to each player makes macOS
//! ask the user to let AudioMosh control it (`NSAppleEventsUsageDescription`). Until they answer,
//! the script times out and the pause falls back to a mute.
//!
//! **Mute.** A tap holds exactly the processes its share picked, and `CATapMuteBehavior::
//! MutedWhenTapped` keeps them off the speakers while AudioMosh reads the tap. So the stream the
//! mixer rules mute is the share's tap, which the capture lists while it runs
//! (`capture::macos::taps`). A tap is a stream only once it has delivered sound, which proves that
//! macOS lets AudioMosh record: a switch without that permission once stopped Core Audio. So a
//! silent player is not muted at first, and the check every 2 s mutes it once it plays. Each switch
//! has a deadline (`capture::macos_shared`). The tap still hands the app's audio over, so a friend
//! on 0.4.0 who listens in Mix or Solo keeps hearing it. The mute ends with the tap, so repair has
//! nothing to do. That a crash ends it too is expected and unproven (`silencing::tap::crash`).

use std::cell::RefCell;
use std::time::Duration;

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSString;

use super::apple;
use super::media::{self, Players, Status};
use super::mixer::{self, Listing, Mixer};
use super::{
    Can, ControlError, MediaAction, Muted, PauseResult, Paused, PlayResult, PlayerRef, PressResult,
    ResumeResult, Support, Target, Unmuted,
};
use crate::capture::{self, AppInfo, AppMatch};
use crate::playing::osa;
use crate::silencing::tap;

const OSASCRIPT: &str = "/usr/bin/osascript";
/// A script that takes longer counts as unanswered. A first script waits on macOS's prompt.
const TIMEOUT: Duration = Duration::from_secs(2);
/// A state or `done`.
const MAX_OUT: usize = 64;

fn backend(e: impl std::fmt::Display) -> ControlError {
    ControlError::Backend(e.to_string())
}

/// By the kind of share only, as on the other systems: the share sheet asks before any app is
/// picked. A share with no player AppleScript reaches, such as Safari, cannot pause, and its pause
/// falls back to a mute.
pub fn support(target: &Target) -> Support {
    Support {
        pause: true,
        mute: matches!(target, Target::Apps(_)) && capture::macos::can_tap(),
    }
}

/// The pid of the app that runs under `bundle`, the lowest if several do.
fn pid_of(bundle: &str) -> Option<i32> {
    autoreleasepool(|_| {
        NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle))
            .to_vec()
            .iter()
            .map(|app| app.processIdentifier())
            .filter(|&pid| pid > 0)
            .min()
    })
}

/// Spotify and Music, named by bundle id.
struct Scripts;

fn script(program: &str) -> Result<String, osa::RunError> {
    osa::run(OSASCRIPT, &[], program, TIMEOUT, MAX_OUT)
}

impl Players for Scripts {
    fn owner(&self, name: &str) -> media::Owner {
        pid_of(name).map_or(media::Owner::Gone, |pid| media::Owner::Is(pid.to_string()))
    }

    fn status(&self, name: &str) -> Option<Status> {
        apple::parse_status(&script(&apple::status_script(name)).ok()?)
    }

    fn can(&self, _: &str, property: &str) -> bool {
        apple::can(property)
    }

    fn call(&self, name: &str, method: &str) -> Result<(), ControlError> {
        let command = apple::command(method)
            .ok_or_else(|| ControlError::Backend(format!("the player cannot {method}")))?;
        let out = script(&apple::call_script(name, command)).map_err(|e| match e {
            // The player may still act on it.
            osa::RunError::Late => ControlError::Timeout,
            e => backend(e),
        })?;
        if apple::parse_call(&out) {
            Ok(())
        } else {
            Err(ControlError::Backend("the player quit".into()))
        }
    }
}

/// The players `target` captures that run now.
fn refs(target: &Target) -> Vec<PlayerRef> {
    // Only to match an app share by bundle id, so a failure falls back to names. The listing has
    // no deadline, so it does not start while another call may hang in Core Audio.
    let apps = if tap::unanswered() {
        Vec::new()
    } else {
        capture::list_apps().unwrap_or_default()
    };
    osa::candidates(target, &apps)
        .into_iter()
        .filter_map(|p| {
            Some(PlayerRef {
                name: p.bundle.to_owned(),
                owner: pid_of(p.bundle)?.to_string(),
            })
        })
        .collect()
}

pub fn pause(target: &Target) -> Result<PauseResult, ControlError> {
    Ok(media::pause(&Scripts, &refs(target)))
}

pub fn play(target: &Target) -> Result<PlayResult, ControlError> {
    if !matches!(target, Target::Apps(_)) {
        return Ok(PlayResult::Nothing);
    }
    Ok(media::play(&Scripts, &refs(target)))
}

pub fn can(target: &Target) -> Result<Can, ControlError> {
    Ok(media::can(&Scripts, &refs(target)))
}

pub fn press(target: &Target, action: MediaAction) -> Result<PressResult, ControlError> {
    media::press(&Scripts, &refs(target), action)
}

pub fn resume(paused: &Paused) -> Result<ResumeResult, ControlError> {
    Ok(media::resume(&Scripts, paused))
}

pub fn check_paused(paused: &mut Paused) -> Result<bool, ControlError> {
    Ok(media::check(&Scripts, paused))
}

/// The taps of the app shares that run, one stream each. `pick` reads what `streams` listed, and
/// `set_mute` touches only taps of the apps `pick` was asked for.
#[derive(Default)]
struct Taps {
    listed: RefCell<Vec<capture::macos::LiveTap>>,
    apps: RefCell<Vec<AppMatch>>,
}

impl Mixer for Taps {
    fn streams(&self) -> Listing {
        let taps = capture::macos::taps();
        let streams = taps
            .iter()
            .map(|t| {
                let info = AppInfo {
                    node: t.id,
                    name: String::new(),
                    node_name: String::new(),
                    binary: None,
                    pid: None,
                };
                (info, t.muted)
            })
            .collect();
        *self.listed.borrow_mut() = taps;
        Listing {
            streams,
            unread: None,
        }
    }

    fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError> {
        capture::macos::set_taps_muted(&self.apps.borrow(), changes).map_err(backend)
    }

    /// A share's tap, found by the matches the share was opened with: the hand-off's target is
    /// made from the same capture target.
    fn pick(&self, _: &[AppInfo], apps: &[AppMatch], _: &[u32], _: u32) -> Vec<u32> {
        *self.apps.borrow_mut() = apps.to_vec();
        self.listed
            .borrow()
            .iter()
            .filter(|t| t.apps == apps)
            .map(|t| t.id)
            .collect()
    }
}

pub fn mute(
    target: &Target,
    record: &mut dyn FnMut(&Muted) -> bool,
) -> Result<Muted, ControlError> {
    match target {
        Target::Apps(matches) => mixer::mute(&Taps::default(), matches, std::process::id(), record),
        Target::Everything { .. } => Err(ControlError::Unsupported),
    }
}

/// False too once Core Audio is stuck: no mute is kept or added then, so the hand-off lets go.
pub fn check_muted(muted: &mut Muted) -> Result<bool, ControlError> {
    if tap::stuck() {
        return Ok(false);
    }
    mixer::check(&Taps::default(), muted, std::process::id())
}

/// Never `Whole(0)`: a mute ends with its tap, so with no tap left nothing is muted.
pub fn unmute(muted: &Muted) -> Result<Unmuted, ControlError> {
    let unmuted = mixer::unmute(&Taps::default(), muted, std::process::id())?;
    Ok(match unmuted {
        Unmuted::Whole(n) => Unmuted::Whole(n.max(1)),
        part => part,
    })
}

#[cfg(test)]
mod tests {
    mod live {
        use super::super::super::{
            MediaAction, PauseResult, PlayResult, PressResult, ResumeResult, Target, Unmuted, can,
            check_muted, check_paused, mute, pause, play, press, resume, unmute,
        };
        use super::super::{Scripts, pid_of};
        use crate::capture::macos::taps;
        use crate::capture::{AppMatch, CaptureTarget, list_apps, open};
        use crate::codec::testutil::{left, peak, sine_stereo, wav};
        use crate::control::media::{Players, Status};
        use std::process::{Child, Command, Stdio};
        use std::time::{Duration, Instant};

        struct Player(Child);

        impl Drop for Player {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        fn tone_allowed() -> bool {
            let allowed = std::env::var_os("MOSH_TEST_TONE").is_some();
            if !allowed {
                println!("skipped: set MOSH_TEST_TONE to play out loud");
            }
            allowed
        }

        /// The 440 Hz level of the next `secs` seconds of a capture.
        fn level(cap: &mut crate::capture::Capture, secs: usize) -> f64 {
            let mut all = Vec::new();
            let end = Instant::now() + Duration::from_secs(secs as u64 + 5);
            while all.len() < 48_000 * 2 * secs && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
                cap.read(&mut all);
            }
            assert!(all.len() >= 48_000 * 2 * secs, "only {} samples", all.len());
            // The second half, from a whole frame.
            peak(&left(&all[all.len() / 4 * 2..]), 48_000.0, 430.0, 450.0).1
        }

        /// macOS has no null sink, so the tone plays out loud, and the tester listens for the mute.
        #[test]
        #[ignore = "plays a tone out loud: stop any screen share with audio, then run with \
                    MOSH_TEST_TONE=1; needs macOS 14.2 and audio capture permission"]
        fn mutes_the_tap_of_a_shared_app_and_still_hears_it() {
            if !tone_allowed() {
                return;
            }
            let path = std::env::temp_dir().join("audiomosh-handoff-440hz.wav");
            let tone = sine_stereo(440.0, 44_100.0, 0.2, 0, 44_100 * 20);
            std::fs::write(&path, wav(44_100, &tone)).unwrap();
            let _player = Player(
                Command::new("afplay")
                    .arg(&path)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("afplay"),
            );
            let end = Instant::now() + Duration::from_secs(5);
            while !list_apps()
                .unwrap()
                .iter()
                .any(|a| a.binary.as_deref() == Some("afplay"))
            {
                assert!(Instant::now() < end, "afplay never played");
                std::thread::sleep(Duration::from_millis(100));
            }
            let apps = vec![AppMatch::Binary("afplay".into())];
            let mut cap = open(CaptureTarget::Apps(apps.clone())).unwrap();
            let target = Target::Apps(apps.clone());
            let unmuted = level(&mut cap, 2);

            let mut recorded = None;
            let mut muted = mute(&target, &mut |m| {
                recorded = Some(m.clone());
                true
            })
            .unwrap();
            assert_eq!(recorded.as_ref(), Some(&muted));
            assert_eq!(muted.ours.len(), 1, "{muted:?}");
            println!("MUTED: the tone should be silent on the speakers for 4 s");
            let while_muted = level(&mut cap, 4);
            assert!(check_muted(&mut muted).unwrap());
            assert!(taps().iter().any(|t| t.apps == apps && t.muted));
            assert!(matches!(unmute(&muted).unwrap(), Unmuted::Whole(n) if n >= 1));
            println!("UNMUTED: the tone should be back");
            println!("440 Hz in the share: unmuted {unmuted:.3}, muted {while_muted:.3}");
            assert!(
                while_muted > unmuted / 2.0,
                "the share went quiet with the mute"
            );
            std::thread::sleep(Duration::from_secs(2));

            drop(cap);
            assert!(!taps().iter().any(|t| t.apps == apps));
            assert_eq!(
                unmute(&muted).unwrap(),
                Unmuted::Whole(1),
                "a mute ends with its tap"
            );
        }

        /// The first of Spotify and Music that plays.
        fn playing() -> Option<(&'static str, &'static str)> {
            [
                ("com.spotify.client", "Spotify"),
                ("com.apple.Music", "Music"),
            ]
            .into_iter()
            .find(|(bundle, _)| Scripts.status(bundle) == Some(Status::Playing))
        }

        fn wait_for(bundle: &str, status: Status) {
            let end = Instant::now() + Duration::from_secs(5);
            while Scripts.status(bundle) != Some(status) {
                assert!(Instant::now() < end, "{bundle} never {status:?}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }

        /// Pauses, resumes and plays whichever of Spotify and Music plays, then presses its
        /// Play/Pause twice as the room would. The first run makes macOS ask to let the terminal
        /// control it: allow it, then run again.
        #[test]
        #[ignore = "pauses the Spotify or Music that plays out loud: start one playing, then run \
                    with MOSH_TEST_TONE=1"]
        fn pauses_resumes_and_plays_spotify_or_music() {
            if !tone_allowed() {
                return;
            }
            let Some((bundle, name)) = playing() else {
                println!("skipped: start Spotify or Music playing first");
                return;
            };
            assert!(pid_of(bundle).is_some());
            let target = Target::Apps(vec![AppMatch::Name(name.into())]);

            let PauseResult::Paused(mut paused) = pause(&target).unwrap() else {
                panic!("{name} did not pause");
            };
            assert_eq!(paused.players.len(), 1, "{paused:?}");
            assert_eq!(paused.players[0].name, bundle);
            wait_for(bundle, Status::Paused);
            assert!(check_paused(&mut paused).unwrap());
            assert_eq!(resume(&paused).unwrap(), ResumeResult::Resumed);
            wait_for(bundle, Status::Playing);

            // A pick plays the player whoever paused it, and nothing while it plays.
            assert_eq!(play(&target).unwrap(), PlayResult::Nothing);
            Scripts.call(bundle, "Pause").unwrap();
            wait_for(bundle, Status::Paused);
            assert_eq!(play(&target).unwrap(), PlayResult::Played);
            wait_for(bundle, Status::Playing);

            // The room's keys.
            let offers = can(&target).unwrap();
            assert!(
                offers.next && offers.previous && offers.play_pause,
                "{offers:?}"
            );
            assert_eq!(
                press(&target, MediaAction::PlayPause).unwrap(),
                PressResult::Done
            );
            wait_for(bundle, Status::Paused);
            press(&target, MediaAction::PlayPause).unwrap();
            wait_for(bundle, Status::Playing);
        }
    }
}
