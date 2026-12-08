//! Muting a shared app's PipeWire streams through each stream node's `Props` (`mute`).
//!
//! The mute applies in the stream's audioconvert, before its output ports, so AudioMosh's capture
//! of the app goes silent too. WirePlumber stores a stream's mute per app and gives the app's next
//! stream the stored value. [`Pw`] runs the rules of [`super::super::mixer`] on the real server.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use pipewire as pw;
use pw::spa::param::ParamType;
use pw::spa::pod::serialize::PodSerializer;
use pw::spa::pod::{Object, Pod, Property, PropertyFlags, Value};
use pw::spa::utils::{Id, SpaTypes};
use pw::types::ObjectType;

use super::super::super::capture::AppInfo;
use super::super::super::capture::linux::{APP_CLASS, Conn, fresh_graph, watch};
use super::super::ControlError;
use super::super::mixer::{Listing, Mixer};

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

impl Pw {
    fn read_streams(&self) -> Result<Vec<(AppInfo, bool)>, ControlError> {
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
}

impl Mixer for Pw {
    /// PipeWire lists every stream or none.
    fn streams(&self) -> Listing {
        self.read_streams().into()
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

    #[test]
    fn the_mute_pod_round_trips() {
        for want in [true, false] {
            let bytes = mute_pod(want);
            let pod = Pod::from_bytes(&bytes).unwrap();
            assert_eq!(parse_mute(pod), Some(want));
        }
    }
}
