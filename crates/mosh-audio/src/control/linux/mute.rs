//! Muting a shared app's PipeWire streams through each stream node's `Props` (`mute`).
//!
//! The mute applies in the stream's audioconvert, before its output ports, so AudioMosh's capture
//! of the app goes silent too. WirePlumber stores a stream's mute per app and gives the app's next
//! stream the stored value, so a mute left behind outlives the app. That is why the session keeps
//! a journal of what it muted and repairs it. The rules run against the small [`Mixer`] trait, so
//! tests use a fake. [`Pw`] is the real server.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use pipewire as pw;
use pw::spa::param::ParamType;
use pw::spa::pod::serialize::PodSerializer;
use pw::spa::pod::{Object, Pod, Property, PropertyFlags, Value};
use pw::spa::utils::{Id, SpaTypes};
use pw::types::ObjectType;

use super::super::super::capture::linux::{APP_CLASS, Conn, fresh_graph, watch};
use super::super::super::capture::{AppInfo, AppMatch, CaptureTarget, selected};
use super::super::{ControlError, Muted};

/// What the hand-off needs from the audio server.
pub trait Mixer {
    /// Every app stream with whether it is muted. A stream whose mute is unknown is left out.
    fn streams(&self) -> Result<Vec<(AppInfo, bool)>, ControlError>;
    /// Sets the mute of each node.
    fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError>;
}

/// The streams of `apps` with their mute, AudioMosh's own left out.
fn streams_of(
    mixer: &impl Mixer,
    apps: &[AppMatch],
    own_pid: u32,
) -> Result<Vec<(u32, bool)>, ControlError> {
    let streams = mixer.streams()?;
    let infos: Vec<AppInfo> = streams.iter().map(|(a, _)| a.clone()).collect();
    let picked = selected(&infos, &CaptureTarget::Apps(apps.to_vec()), own_pid);
    Ok(streams
        .into_iter()
        .filter(|(a, _)| picked.contains(&a.node))
        .map(|(a, muted)| (a.node, muted))
        .collect())
}

/// Mutes every stream of `apps` that is not muted. Streams the user muted already are noted as
/// theirs, so an unmute leaves them muted. `record` gets the plan before anything changes, and
/// stops it by returning false.
pub fn mute(
    mixer: &impl Mixer,
    apps: &[AppMatch],
    own_pid: u32,
    record: &mut dyn FnMut(&Muted) -> bool,
) -> Result<Muted, ControlError> {
    let streams = streams_of(mixer, apps, own_pid)?;
    let (theirs, ours): (Vec<_>, Vec<_>) = streams.into_iter().partition(|(_, muted)| *muted);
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
pub fn check(mixer: &impl Mixer, muted: &mut Muted, own_pid: u32) -> Result<bool, ControlError> {
    let streams = streams_of(mixer, &muted.apps, own_pid)?;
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
        .filter(|(_, m)| !m)
        .map(|&(n, _)| (n, true))
        .collect();
    mixer.set_mute(&to_mute)?;
    muted.ours.extend(new.iter().map(|(n, _)| n));
    Ok(true)
}

/// Unmutes every muted stream of the apps except those the user had muted. Returns how many
/// streams the apps have now: with none, WirePlumber may still hold the stored mute, and only the
/// app's next stream can be unmuted.
pub fn unmute(mixer: &impl Mixer, muted: &Muted, own_pid: u32) -> Result<usize, ControlError> {
    let streams = streams_of(mixer, &muted.apps, own_pid)?;
    let changes: Vec<(u32, bool)> = streams
        .iter()
        .filter(|(n, m)| *m && !muted.theirs.contains(n))
        .map(|&(n, _)| (n, false))
        .collect();
    mixer.set_mute(&changes)?;
    Ok(streams.len())
}

fn backend(what: &str) -> impl Fn(pw::Error) -> ControlError + '_ {
    move |e| ControlError::Backend(format!("{what}: {e}"))
}

fn mute_pod(mute: bool) -> Vec<u8> {
    let obj = Object {
        type_: SpaTypes::ObjectParamProps.as_raw(),
        id: ParamType::Props.as_raw(),
        properties: vec![Property {
            key: pw::spa::sys::SPA_PROP_mute,
            flags: PropertyFlags::empty(),
            value: Value::Bool(mute),
        }],
    };
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(obj))
        .expect("serializing into a Vec cannot fail")
        .0
        .into_inner()
}

/// The `mute` of a `Props` param, if it has one.
fn parse_mute(pod: &Pod) -> Option<bool> {
    pod.as_object()
        .ok()?
        .find_prop(Id(pw::spa::sys::SPA_PROP_mute))?
        .value()
        .get_bool()
        .ok()
}

/// The PipeWire server of the user's session.
pub struct Pw;

/// A bound node and the listener `f` made for it, if any.
type BoundNode = (Option<pw::node::NodeListener>, pw::node::Node);

/// App stream nodes bound on one connection, each with what `f` made for it. Dropping it lets
/// them go.
struct Bound {
    _listener: pw::registry::Listener,
    _nodes: Rc<RefCell<Vec<BoundNode>>>,
}

/// Calls `f` with each app stream node as the registry announces it on `conn`, bound.
fn bind_app_nodes(
    conn: &Conn,
    f: impl Fn(u32, &pw::node::Node) -> Option<pw::node::NodeListener> + 'static,
) -> Result<Bound, ControlError> {
    let registry = conn
        .core
        .get_registry_rc()
        .map_err(backend("reading the PipeWire registry"))?;
    let nodes: Rc<RefCell<Vec<_>>> = Rc::default();
    let listener = registry
        .add_listener_local()
        .global({
            let (registry, nodes) = (registry.clone(), nodes.clone());
            move |g| {
                let app = g.type_ == ObjectType::Node
                    && g.props.and_then(|p| p.get("media.class")) == Some(APP_CLASS);
                if !app {
                    return;
                }
                if let Ok(node) = registry.bind::<pw::node::Node, _>(g) {
                    let listener = f(g.id, &node);
                    nodes.borrow_mut().push((listener, node));
                }
            }
        })
        .register();
    Ok(Bound {
        _listener: listener,
        _nodes: nodes,
    })
}

/// A server that does not answer is given up on: before a mute is sent nothing has changed, and
/// a mute sent but not confirmed counts as failed, which leaves it to the journal's repair.
fn roundtrip(conn: &Conn) -> Result<(), ControlError> {
    conn.roundtrip_within(std::time::Duration::from_secs(2))
        .map_err(|e| ControlError::Backend(e.to_string()))
}

impl Mixer for Pw {
    fn streams(&self) -> Result<Vec<(AppInfo, bool)>, ControlError> {
        let conn = Conn::new().map_err(backend("connecting to PipeWire"))?;
        let graph = fresh_graph();
        let _watch = watch(&conn.core, &graph).map_err(backend("watching PipeWire"))?;
        let mutes: Rc<RefCell<HashMap<u32, bool>>> = Rc::default();
        let _bound = bind_app_nodes(&conn, {
            let mutes = mutes.clone();
            move |id, node| {
                let mutes = mutes.clone();
                let listener = node
                    .add_listener_local()
                    .param(move |_, _, _, _, pod| {
                        if let Some(m) = pod.and_then(parse_mute) {
                            mutes.borrow_mut().insert(id, m);
                        }
                    })
                    .register();
                node.enum_params(0, Some(ParamType::Props), 0, u32::MAX);
                Some(listener)
            }
        })?;
        // The globals, then the info and params of the bound objects, then any stragglers.
        for _ in 0..3 {
            roundtrip(&conn)?;
        }
        let apps = graph.borrow().apps();
        let mutes = mutes.borrow();
        Ok(apps
            .into_iter()
            .filter_map(|a| {
                let m = *mutes.get(&a.node)?;
                Some((a, m))
            })
            .collect())
    }

    fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError> {
        if changes.is_empty() {
            return Ok(());
        }
        let want: HashMap<u32, bool> = changes.iter().copied().collect();
        let conn = Conn::new().map_err(backend("connecting to PipeWire"))?;
        let _bound = bind_app_nodes(&conn, move |id, node| {
            if let Some(&m) = want.get(&id) {
                let bytes = mute_pod(m);
                if let Some(pod) = Pod::from_bytes(&bytes) {
                    node.set_param(ParamType::Props, 0, pod);
                }
            }
            None
        })?;
        roundtrip(&conn)?;
        roundtrip(&conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Streams by node: (app, muted). Records every change.
    #[derive(Default)]
    struct Fake {
        streams: RefCell<Vec<(AppInfo, bool)>>,
        changes: RefCell<Vec<(u32, bool)>>,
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
        fn streams(&self) -> Result<Vec<(AppInfo, bool)>, ControlError> {
            Ok(self.streams.borrow().clone())
        }
        fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError> {
            for &(n, m) in changes {
                self.changes.borrow_mut().push((n, m));
                self.set(n, m);
            }
            Ok(())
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
        assert_eq!(unmute(&m, &muted, OWN).unwrap(), 2);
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
        assert_eq!(unmute(&m, &muted, OWN).unwrap(), 2);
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
        assert_eq!(unmute(&m, &muted, OWN).unwrap(), 0);
        assert!(m.changes.borrow().is_empty());
    }

    #[test]
    fn the_mute_pod_round_trips() {
        for want in [true, false] {
            let bytes = mute_pod(want);
            let pod = Pod::from_bytes(&bytes).unwrap();
            assert_eq!(parse_mute(pod), Some(want));
        }
    }
}
