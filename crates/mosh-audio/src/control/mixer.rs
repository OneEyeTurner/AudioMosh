//! The rules for muting a shared app's streams, the same on every OS that mutes per stream.
//!
//! A stream is what the audio server lets AudioMosh mute one at a time: a PipeWire stream node on
//! Linux, a process's audio sessions on Windows, the share's process tap on macOS. Each platform
//! implements the small [`Mixer`] trait, and these rules run on it, so tests use a fake. PipeWire
//! and Windows remember a mute and give it to the app's next stream, so a mute left behind outlives
//! the app. That is why the hand-off keeps a journal of what it muted and repairs it. A tap's mute
//! ends with the tap.

use crate::capture::{AppInfo, AppMatch, CaptureTarget, selected};

use super::{ControlError, Muted, Unmuted};

/// What the audio server listed: the app streams it could read, each with whether it is muted,
/// and why a part of it could not be read, such as one output device on Windows.
pub struct Listing {
    pub streams: Vec<(AppInfo, bool)>,
    pub unread: Option<ControlError>,
}

impl From<Result<Vec<(AppInfo, bool)>, ControlError>> for Listing {
    /// A listing read in one part.
    fn from(read: Result<Vec<(AppInfo, bool)>, ControlError>) -> Listing {
        let (streams, unread) = gather([read]);
        Listing { streams, unread }
    }
}

impl Listing {
    /// The streams, if every part was read.
    fn whole(self) -> Result<Vec<(AppInfo, bool)>, ControlError> {
        self.unread.map_or(Ok(self.streams), Err)
    }
}

/// A listing read in parts, such as one per output device on Windows: what every part that was
/// read holds, and the error of the first part that was not. That error makes the listing
/// `unread`, so an unmute does not report done while the part left out may hold the mute.
pub fn gather<T, E>(parts: impl IntoIterator<Item = Result<Vec<T>, E>>) -> (Vec<T>, Option<E>) {
    let mut read = Vec::new();
    let mut unread = None;
    for part in parts {
        match part {
            Ok(items) => read.extend(items),
            Err(e) => {
                unread.get_or_insert(e);
            }
        }
    }
    (read, unread)
}

/// What the hand-off needs from the audio server.
pub trait Mixer {
    /// Whether only AudioMosh can mute a stream here. A stream that a mute finds muted is then no
    /// choice of the user's: it is muted again and held as ours.
    const ONLY_OURS: bool = false;

    /// Every app stream with whether it is muted. A stream whose mute is unknown is left out, and
    /// so are the streams of a part that cannot be read. Nothing read at all is `unread` with no
    /// streams.
    fn streams(&self) -> Listing;
    /// Sets the mute of each stream.
    fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError>;
    /// The streams among `streams` that `apps` picks, AudioMosh's own left out: by default those
    /// the capture picks. `ours` are the streams the mute holds. A platform whose stream ids are
    /// never reused may keep those too, so a stream of a process the shared app started is still
    /// unmuted after the app itself quit. PipeWire reuses node ids, so Linux does not.
    fn pick(&self, streams: &[AppInfo], apps: &[AppMatch], ours: &[u32], own_pid: u32) -> Vec<u32> {
        let _ = ours;
        selected(streams, &CaptureTarget::Apps(apps.to_vec()), own_pid)
    }
}

/// The streams of `apps` among `streams` with their mute, AudioMosh's own left out.
fn streams_of(
    mixer: &impl Mixer,
    streams: Vec<(AppInfo, bool)>,
    apps: &[AppMatch],
    ours: &[u32],
    own_pid: u32,
) -> Vec<(u32, bool)> {
    let infos: Vec<AppInfo> = streams.iter().map(|(a, _)| a.clone()).collect();
    let picked = mixer.pick(&infos, apps, ours, own_pid);
    streams
        .into_iter()
        .filter(|(a, _)| picked.contains(&a.node))
        .map(|(a, muted)| (a.node, muted))
        .collect()
}

/// Mutes every stream of `apps` that is not muted. Streams the user muted already are noted as
/// theirs, so an unmute leaves them muted. `record` gets the plan before anything changes, and
/// stops it by returning false.
pub fn mute<M: Mixer>(
    mixer: &M,
    apps: &[AppMatch],
    own_pid: u32,
    record: &mut dyn FnMut(&Muted) -> bool,
) -> Result<Muted, ControlError> {
    let streams = streams_of(mixer, mixer.streams().whole()?, apps, &[], own_pid);
    let (theirs, ours): (Vec<_>, Vec<_>) = streams
        .into_iter()
        .partition(|(_, muted)| *muted && !M::ONLY_OURS);
    let muted = Muted {
        apps: apps.to_vec(),
        ours: ours.into_iter().map(|(n, _)| n).collect(),
        theirs: theirs.into_iter().map(|(n, _)| n).collect(),
    };
    if !record(&muted) {
        return Err(ControlError::Backend(
            "the mute could not be recorded, so it did not happen".into(),
        ));
    }
    mixer.set_mute(&muted.ours.iter().map(|&n| (n, true)).collect::<Vec<_>>())?;
    Ok(muted)
}

/// Keeps `muted` in place: mutes the streams the app opened since and takes them as ours, since
/// WirePlumber gives a new stream the app's stored mute. Returns false when the user unmuted one
/// of ours: the hand-off then unmutes the rest.
pub fn check<M: Mixer>(mixer: &M, muted: &mut Muted, own_pid: u32) -> Result<bool, ControlError> {
    let all = mixer.streams().whole()?;
    let streams = streams_of(mixer, all, &muted.apps, &muted.ours, own_pid);
    let live: Vec<u32> = streams.iter().map(|(n, _)| *n).collect();
    muted.ours.retain(|n| live.contains(n));
    muted.theirs.retain(|n| live.contains(n));
    if streams.iter().any(|(n, m)| !m && muted.ours.contains(n)) {
        return Ok(false);
    }
    let new: Vec<(u32, bool)> = streams
        .into_iter()
        .filter(|(n, _)| !muted.ours.contains(n) && !muted.theirs.contains(n))
        .collect();
    let to_mute: Vec<(u32, bool)> = new
        .iter()
        .filter(|(_, m)| !m || M::ONLY_OURS)
        .map(|&(n, _)| (n, true))
        .collect();
    mixer.set_mute(&to_mute)?;
    muted.ours.extend(new.iter().map(|(n, _)| n));
    Ok(true)
}

/// Unmutes every muted stream of the apps except those the user had muted. With every part read,
/// says how many streams the apps have now: with none, WirePlumber may still hold the stored
/// mute, and only the app's next stream can be unmuted. With a part left out, the streams read
/// are unmuted and the mute that part may still hold is left: a later try then leaves the
/// streams read alone, so it never undoes a mute the user puts on one of them. With no stream of
/// the apps read, nothing changed, and the part's error says why.
pub fn unmute(mixer: &impl Mixer, muted: &Muted, own_pid: u32) -> Result<Unmuted, ControlError> {
    let Listing { streams, unread } = mixer.streams();
    let streams = streams_of(mixer, streams, &muted.apps, &muted.ours, own_pid);
    let changes: Vec<(u32, bool)> = streams
        .iter()
        .filter(|(n, m)| *m && !muted.theirs.contains(n))
        .map(|&(n, _)| (n, false))
        .collect();
    mixer.set_mute(&changes)?;
    match unread {
        None => Ok(Unmuted::Whole(streams.len())),
        Some(e) if streams.is_empty() => Err(e),
        Some(_) => {
            let mut left = muted.clone();
            for (n, _) in streams {
                left.ours.retain(|&o| o != n);
                if !left.theirs.contains(&n) {
                    left.theirs.push(n);
                }
            }
            Ok(Unmuted::Part(left))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Streams by node: (app, muted). Records every change.
    #[derive(Default)]
    struct Fake {
        streams: RefCell<Vec<(AppInfo, bool)>>,
        changes: RefCell<Vec<(u32, bool)>>,
        /// Keeps the streams a mute holds, as Windows does.
        keeps: bool,
        /// A stream whose change fails, after the others are made.
        fails: Option<u32>,
        /// Streams on an output device that cannot be read, as on Windows.
        unreadable: RefCell<Vec<u32>>,
    }

    fn app(node: u32, name: &str, pid: u32) -> AppInfo {
        AppInfo {
            node,
            name: name.into(),
            node_name: name.into(),
            binary: Some(name.to_lowercase()),
            pid: Some(pid),
        }
    }

    impl Fake {
        fn with(streams: &[(u32, &str, bool)]) -> Fake {
            let f = Fake::default();
            for &(node, name, muted) in streams {
                f.streams.borrow_mut().push((app(node, name, node), muted));
            }
            f
        }
        fn muted(&self, node: u32) -> bool {
            self.streams
                .borrow()
                .iter()
                .find(|(a, _)| a.node == node)
                .unwrap()
                .1
        }
        fn set(&self, node: u32, muted: bool) {
            for s in self.streams.borrow_mut().iter_mut() {
                if s.0.node == node {
                    s.1 = muted;
                }
            }
        }
    }

    impl Mixer for Fake {
        /// Each stream on an output device of its own, gathered as Windows gathers its devices.
        fn streams(&self) -> Listing {
            let unreadable = self.unreadable.borrow();
            let (streams, unread) = gather(self.streams.borrow().iter().map(|s| {
                if unreadable.contains(&s.0.node) {
                    Err(ControlError::Backend("a device cannot be read".into()))
                } else {
                    Ok(vec![s.clone()])
                }
            }));
            Listing { streams, unread }
        }
        fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError> {
            for &(n, m) in changes {
                if self.fails == Some(n) {
                    continue;
                }
                self.changes.borrow_mut().push((n, m));
                self.set(n, m);
            }
            match self.fails {
                Some(n) if changes.iter().any(|c| c.0 == n) => {
                    Err(ControlError::Backend("refused".into()))
                }
                _ => Ok(()),
            }
        }
        fn pick(
            &self,
            streams: &[AppInfo],
            apps: &[AppMatch],
            ours: &[u32],
            own_pid: u32,
        ) -> Vec<u32> {
            let mut picked = selected(streams, &CaptureTarget::Apps(apps.to_vec()), own_pid);
            if self.keeps {
                let kept: Vec<u32> = ours
                    .iter()
                    .filter(|n| !picked.contains(n))
                    .copied()
                    .collect();
                picked.extend(kept);
            }
            picked
        }
    }

    const OWN: u32 = 999;

    fn spotify() -> Vec<AppMatch> {
        vec![AppMatch::Name("Spotify".into())]
    }

    #[test]
    fn mutes_the_app_only_and_unmutes_what_it_muted() {
        let m = Fake::with(&[
            (1, "Spotify", false),
            (2, "Spotify", true),
            (3, "Game", false),
        ]);
        let muted = mute(&m, &spotify(), OWN, &mut |_| true).unwrap();
        assert_eq!(
            (muted.ours.as_slice(), muted.theirs.as_slice()),
            (&[1][..], &[2][..])
        );
        assert!(m.muted(1) && !m.muted(3));
        assert_eq!(unmute(&m, &muted, OWN).unwrap(), Unmuted::Whole(2));
        assert!(!m.muted(1));
        assert!(m.muted(2), "the user muted that stream");
        assert_eq!(*m.changes.borrow(), [(1, true), (1, false)]);
    }

    #[test]
    fn never_touches_audiomosh_s_own_streams() {
        let m = Fake::with(&[(1, "Spotify", false)]);
        m.streams
            .borrow_mut()
            .push((app(OWN, "Spotify", OWN), false));
        let muted = mute(&m, &spotify(), OWN, &mut |_| true).unwrap();
        assert_eq!(muted.ours, [1]);
        assert!(!m.muted(OWN));
    }

    #[test]
    fn new_streams_are_muted_and_a_hand_unmute_releases() {
        let m = Fake::with(&[(1, "Spotify", false)]);
        let mut muted = mute(&m, &spotify(), OWN, &mut |_| true).unwrap();
        // A new stream, and one WirePlumber muted with the app's stored mute.
        m.streams.borrow_mut().push((app(4, "Spotify", 4), false));
        m.streams.borrow_mut().push((app(5, "Spotify", 5), true));
        assert!(check(&m, &mut muted, OWN).unwrap());
        assert!(m.muted(4));
        assert_eq!(muted.ours, [1, 4, 5]);
        // Stream 1 closed: forgotten, not a release.
        m.streams.borrow_mut().retain(|(a, _)| a.node != 1);
        assert!(check(&m, &mut muted, OWN).unwrap());
        assert_eq!(muted.ours, [4, 5]);
        m.set(4, false);
        assert!(!check(&m, &mut muted, OWN).unwrap());
        assert_eq!(unmute(&m, &muted, OWN).unwrap(), Unmuted::Whole(2));
        assert!(!m.muted(5));
    }

    #[test]
    fn the_plan_is_recorded_first_and_a_failed_record_mutes_nothing() {
        let m = Fake::with(&[(1, "Spotify", false), (2, "Spotify", true)]);
        let mut seen = None;
        let muted = mute(&m, &spotify(), OWN, &mut |plan| {
            assert!(!m.muted(1), "muted before the record");
            seen = Some(plan.clone());
            true
        })
        .unwrap();
        assert_eq!(seen, Some(muted));

        let m = Fake::with(&[(1, "Spotify", false)]);
        assert!(mute(&m, &spotify(), OWN, &mut |_| false).is_err());
        assert!(!m.muted(1));
        assert!(m.changes.borrow().is_empty());
    }

    #[test]
    fn unmute_with_no_stream_says_so() {
        let m = Fake::with(&[(3, "Game", false)]);
        let muted = Muted {
            apps: spotify(),
            ours: vec![1],
            theirs: vec![],
        };
        assert_eq!(unmute(&m, &muted, OWN).unwrap(), Unmuted::Whole(0));
        assert!(m.changes.borrow().is_empty());
    }

    /// Windows: each audio session is a stream, and an app can have several, one per device.
    #[test]
    fn a_session_the_app_opens_on_another_device_is_muted_at_the_next_check() {
        let f = Fake::with(&[(1, "Spotify", false)]);
        let mut m = mute(&f, &spotify(), OWN, &mut |_| true).unwrap();
        f.streams.borrow_mut().push((app(2, "Spotify", 1), false));
        assert!(
            check(&f, &mut m, OWN).unwrap(),
            "a new session is not the user's unmute"
        );
        assert!(f.muted(2));
        assert_eq!(m.ours, [1, 2]);
        assert_eq!(unmute(&f, &m, OWN).unwrap(), Unmuted::Whole(2));
        assert!(!f.muted(1) && !f.muted(2));
    }

    /// Windows: an output device that cannot be read keeps the mute it holds, and only that one,
    /// until a later try reads it. The streams the first try read are the user's from then on.
    #[test]
    fn an_unmute_reaches_every_device_it_can_read_and_leaves_the_other_to_a_later_try() {
        let f = Fake::with(&[(1, "Spotify", false), (2, "Spotify", false)]);
        let m = mute(&f, &spotify(), OWN, &mut |_| true).unwrap();
        f.unreadable.borrow_mut().extend([1, 2]);
        assert!(
            unmute(&f, &m, OWN).is_err(),
            "no stream read, nothing reached"
        );
        assert!(f.muted(1) && f.muted(2));

        f.unreadable.borrow_mut().retain(|&n| n == 2);
        let Unmuted::Part(left) = unmute(&f, &m, OWN).unwrap() else {
            panic!("the other device may still hold the mute");
        };
        assert!(!f.muted(1), "the device that can be read is unmuted");
        assert_eq!(
            (left.ours.as_slice(), left.theirs.as_slice()),
            (&[2][..], &[1][..])
        );
        // The user mutes the app on the device that reads: a later try leaves it muted.
        f.set(1, true);
        assert!(matches!(unmute(&f, &left, OWN).unwrap(), Unmuted::Part(_)));
        assert!(f.muted(1), "the user's mute holds");
        f.unreadable.borrow_mut().clear();
        assert_eq!(
            unmute(&f, &left, OWN).unwrap(),
            Unmuted::Whole(2),
            "the try that reads both"
        );
        assert!(!f.muted(2), "unmutes the other device");
        assert!(f.muted(1), "and leaves the user's mute");
    }

    #[test]
    fn a_device_that_cannot_be_read_stops_a_mute_and_a_check() {
        let f = Fake::with(&[(1, "Spotify", false), (2, "Spotify", false)]);
        f.unreadable.borrow_mut().push(2);
        let mut recorded = false;
        let muting = mute(&f, &spotify(), OWN, &mut |_| {
            recorded = true;
            true
        });
        assert!(muting.is_err() && !recorded);
        assert!(f.changes.borrow().is_empty());

        // Ours on both devices, the user's on the one that cannot be read, and a new stream.
        let f = Fake::with(&[
            (1, "Spotify", true),
            (2, "Spotify", true),
            (3, "Spotify", true),
            (4, "Spotify", false),
        ]);
        f.unreadable.borrow_mut().extend([2, 3]);
        let held = Muted {
            apps: spotify(),
            ours: vec![1, 2],
            theirs: vec![3],
        };
        let mut m = held.clone();
        assert!(check(&f, &mut m, OWN).is_err());
        assert_eq!(m, held, "nothing on that device is forgotten");
        assert!(!f.muted(4) && f.changes.borrow().is_empty());
    }

    #[test]
    fn a_mute_that_failed_on_one_stream_is_undone_on_the_others() {
        let f = Fake {
            fails: Some(2),
            ..Fake::with(&[(1, "Spotify", false), (2, "Spotify", false)])
        };
        let mut planned = None;
        assert!(
            mute(&f, &spotify(), OWN, &mut |m| {
                planned = Some(m.clone());
                true
            })
            .is_err()
        );
        assert!(f.muted(1), "the other stream was muted before the failure");
        // Repair after a restart knows only the apps, and finds the muted one.
        let left = Muted {
            ours: vec![],
            theirs: vec![],
            ..planned.unwrap()
        };
        assert_eq!(unmute(&f, &left, OWN).unwrap(), Unmuted::Whole(2));
        assert!(!f.muted(1));
    }

    #[test]
    fn a_platform_that_keeps_its_ids_unmutes_a_stream_its_apps_no_longer_pick() {
        // A launcher's game: picked through the launcher's tree, which has gone.
        for keeps in [true, false] {
            let f = Fake {
                keeps,
                ..Fake::with(&[(2, "Launcher", false)])
            };
            let m = mute(&f, &[AppMatch::Name("Launcher".into())], OWN, &mut |_| true).unwrap();
            assert_eq!(m.ours, [2]);
            f.streams.borrow_mut()[0].0 = app(2, "Game", 2);
            let seen = unmute(&f, &m, OWN).unwrap();
            if keeps {
                assert_eq!(seen, Unmuted::Whole(1));
                assert!(!f.muted(2));
            } else {
                assert_eq!(seen, Unmuted::Whole(0), "left to repair, as on Linux");
                assert!(f.muted(2));
            }
        }
    }
}
