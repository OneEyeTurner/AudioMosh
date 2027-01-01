//! Parking: the captured app's streams move to a null sink AudioMosh owns, so the sharer hears
//! nothing while the capture, which links to the streams themselves, hears everything.
//!
//! This is the plan only: what to write to the `default` metadata, given a mirror of it. The
//! capture's loop in [`super`] holds the mirror and does the writing.

use super::super::AppInfo;
use std::collections::{BTreeMap, HashMap};

/// The metadata keys that say where a stream plays. WirePlumber takes the first that is set.
pub(super) const OBJECT: &str = "target.object";
pub(super) const NODE: &str = "target.node";

/// How often another program may move one parked stream before AudioMosh gives in. WirePlumber's
/// own restore of a saved output is one move and a move in a desktop mixer is two.
const MAX_MOVES: u8 = 8;

/// One value of the `default` metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub kind: Option<String>,
    pub value: String,
}

/// Where a stream was told to play: its `target.object` (a serial or a name) and its
/// `target.node` (an id). Neither means the default output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub object: Option<Meta>,
    pub node: Option<Meta>,
}

/// The routes of the app streams that have one, by node.
pub(super) type Routes = BTreeMap<u32, Route>;

/// An output: what a route can name it by, beside its node id.
#[derive(Debug)]
pub(super) struct Sink {
    pub serial: Option<String>,
    pub name: String,
}

/// A change to the metadata: `value` under `key` for `node`, or the key cleared.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Write {
    pub node: u32,
    pub key: &'static str,
    pub value: Option<Meta>,
}

/// A stream on the park sink, and the route it goes back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParkedStream {
    pub app: AppInfo,
    pub route: Route,
}

struct Parked {
    stream: ParkedStream,
    /// What AudioMosh last wrote for it. Anything else in the mirror came from someone else.
    written: Route,
    moves: u8,
}

/// The park sink's name and the streams on it.
pub(super) struct Park {
    sink: String,
    parked: BTreeMap<u32, Parked>,
}

/// Brings `node`'s entry in `routes` to `to` and adds the writes that do the same on the server.
///
/// WirePlumber saves the output a write names, for the app's next stream, and forgets the saved
/// one on a write that names none. So the write that names the user's output goes last.
fn write(node: u32, to: &Route, node_last: bool, routes: &mut Routes, out: &mut Vec<Write>) {
    let now = routes.entry(node).or_default();
    let mut put = |key, now: &mut Option<Meta>, to: &Option<Meta>| {
        if now != to {
            now.clone_from(to);
            out.push(Write {
                node,
                key,
                value: to.clone(),
            });
        }
    };
    if node_last {
        put(OBJECT, &mut now.object, &to.object);
        put(NODE, &mut now.node, &to.node);
    } else {
        put(NODE, &mut now.node, &to.node);
        put(OBJECT, &mut now.object, &to.object);
    }
}

impl Park {
    pub fn new(sink: String) -> Self {
        Park {
            sink,
            parked: BTreeMap::new(),
        }
    }

    pub fn streams(&self) -> Vec<ParkedStream> {
        self.parked.values().map(|p| p.stream.clone()).collect()
    }

    pub fn made(&self, sinks: &HashMap<u32, Sink>) -> bool {
        sinks.values().any(|s| s.name == self.sink)
    }

    /// The route that parks a stream whose own is `route`. The sink goes by name: WirePlumber
    /// saves an output given by serial as the output of every app with the stream's media role.
    ///
    /// The user's output stays in `target.node`, which WirePlumber ignores while `target.object`
    /// is set but still saves. So the app's next stream finds its way there, after a crash too.
    /// The odd type makes this a change, since a value written twice is no event to WirePlumber.
    fn parking(&self, route: &Route, sinks: &HashMap<u32, Sink>) -> Route {
        let typed = |kind: &str, value| Meta {
            kind: Some(kind.into()),
            value,
        };
        let by_object = route.object.as_ref().and_then(|o| {
            sinks
                .iter()
                .find(|(_, s)| s.serial.as_ref() == Some(&o.value) || s.name == o.value)
                .map(|(id, _)| id.to_string())
        });
        Route {
            object: Some(typed("Spa:String", self.sink.clone())),
            node: by_object
                .or_else(|| Some(route.node.as_ref()?.value.clone()))
                .map(|v| typed("Spa:Int", v)),
        }
    }

    /// Parks the `captured` streams that are not parked yet and lets go of those no longer
    /// captured. A parked stream that someone else moved is parked again, and goes to their
    /// output on restore: WirePlumber restores a saved output just after a stream starts, and may
    /// do so after the stream is parked. Fails when the sink is gone, or when something keeps
    /// moving a stream.
    pub fn follow(
        &mut self,
        captured: &[AppInfo],
        routes: &mut Routes,
        sinks: &HashMap<u32, Sink>,
    ) -> Result<Vec<Write>, String> {
        let mut out = vec![];
        if !self.made(sinks) {
            return if self.parked.is_empty() {
                Ok(out)
            } else {
                Err("its silent output went away".into())
            };
        }
        let gone: Vec<u32> = self.parked.keys().copied().collect();
        for id in gone {
            if !captured.iter().any(|a| a.node == id) {
                self.release(id, routes, &mut out);
            }
        }
        for app in captured {
            let id = app.node;
            let Some(p) = self.parked.get(&id) else {
                let route = routes.get(&id).cloned().unwrap_or_default();
                let written = self.parking(&route, sinks);
                write(id, &written, true, routes, &mut out);
                let stream = ParkedStream {
                    app: app.clone(),
                    route,
                };
                self.parked.insert(
                    id,
                    Parked {
                        stream,
                        written,
                        moves: 0,
                    },
                );
                continue;
            };
            // The server drops a stream's whole entry when the stream ends, and its id may be the
            // next stream's.
            let Some(now) = routes.get(&id).filter(|now| **now != p.written) else {
                continue;
            };
            let mut route = p.stream.route.clone();
            if now.object != p.written.object {
                route.object = now.object.clone();
            }
            if now.node != p.written.node {
                route.node = now.node.clone();
            }
            let (moves, written) = (p.moves + 1, self.parking(&route, sinks));
            let p = self.parked.get_mut(&id).expect("found above");
            p.stream.route = route;
            p.moves = moves;
            if moves > MAX_MOVES {
                return Err(format!("another program keeps moving {}", app.name));
            }
            p.written = written;
            write(id, &p.written, true, routes, &mut out);
        }
        Ok(out)
    }

    fn release(&mut self, id: u32, routes: &mut Routes, out: &mut Vec<Write>) {
        let Some(p) = self.parked.remove(&id) else {
            return;
        };
        // No entry: the stream has ended, and its id may be the next stream's.
        if routes.contains_key(&id) {
            let to = &p.stream.route;
            write(id, to, to.object.is_none(), routes, out);
        }
    }

    /// Gives every parked stream its own route back.
    pub fn restore(mut self, routes: &mut Routes) -> Vec<Write> {
        let mut out = vec![];
        for id in self.parked.keys().copied().collect::<Vec<_>>() {
            self.release(id, routes, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARK: &str = "audiomosh-park-1-0";
    const HEADSET: u32 = 20;

    /// A server's metadata as the writes leave it, and WirePlumber's saved output for the app.
    struct Server {
        mirror: Routes,
        routes: Routes,
        sinks: HashMap<u32, Sink>,
        saved: Option<String>,
    }

    fn meta(kind: &str, value: &str) -> Option<Meta> {
        Some(Meta {
            kind: Some(kind.into()),
            value: value.into(),
        })
    }

    fn app(node: u32) -> AppInfo {
        AppInfo {
            node,
            name: "player".into(),
            node_name: "player".into(),
            binary: None,
            pid: None,
        }
    }

    impl Server {
        fn new(routes: &[(u32, Route)]) -> Self {
            let sink = |serial: &str, name: &str| Sink {
                serial: Some(serial.into()),
                name: name.into(),
            };
            let routes: Routes = routes.iter().cloned().collect();
            Server {
                mirror: routes.clone(),
                routes,
                sinks: [
                    (10, sink("100", "speakers")),
                    (HEADSET, sink("200", "headset")),
                    (30, sink("300", PARK)),
                ]
                .into(),
                saved: Some("headset".into()),
            }
        }

        /// Applies writes the way WirePlumber 0.4 and 0.5 do: a changed value saves the output it
        /// names, by serial for one key and by id for the other, or forgets the saved one.
        fn apply(&mut self, writes: Vec<Write>) {
            for w in writes {
                let r = self.routes.entry(w.node).or_default();
                let now = if w.key == OBJECT {
                    &mut r.object
                } else {
                    &mut r.node
                };
                assert_ne!(*now, w.value, "a write that changes nothing");
                let value = w.value.as_ref().map(|m| m.value.clone());
                self.saved = self
                    .sinks
                    .iter()
                    .find(|(id, s)| {
                        value.is_some()
                            && if w.key == OBJECT {
                                s.serial == value
                            } else {
                                Some(id.to_string()) == value
                            }
                    })
                    .map(|(_, s)| s.name.clone());
                *now = w.value;
            }
            assert_eq!(self.mirror, self.routes);
        }

        fn follow(&mut self, park: &mut Park, nodes: &[u32]) -> Result<usize, String> {
            let apps: Vec<_> = nodes.iter().map(|&n| app(n)).collect();
            let writes = park.follow(&apps, &mut self.mirror, &self.sinks)?;
            let n = writes.len();
            self.apply(writes);
            Ok(n)
        }

        fn restore(&mut self, park: Park) {
            let writes = park.restore(&mut self.mirror);
            self.apply(writes);
        }

        /// Someone else's write, which the mirror sees.
        fn foreign(&mut self, node: u32, route: Route) {
            self.mirror.insert(node, route.clone());
            self.routes.insert(node, route);
        }

        fn plays_on(&self, node: u32) -> Option<&str> {
            Some(&self.routes.get(&node)?.object.as_ref()?.value)
        }
    }

    /// Every way a stream can have been routed comes back as it was, and while the stream is
    /// parked and after, the app's next stream still goes to the output the user chose.
    #[test]
    fn restore_gives_each_stream_its_own_route_back() {
        let by_serial = Route {
            object: meta("Spa:Id", "200"),
            node: None,
        };
        let by_id = Route {
            object: None,
            node: meta("Spa:Id", "20"),
        };
        let both = Route {
            object: meta("Spa:Id", "200"),
            node: meta("Spa:Id", "20"),
        };
        for (route, saved) in [
            (by_serial, Some("headset")),
            (by_id, Some("headset")),
            (both, Some("headset")),
            (Route::default(), None),
        ] {
            let mut server = Server::new(&[(1, route.clone())]);
            let mut park = Park::new(PARK.into());
            server.follow(&mut park, &[1]).unwrap();
            assert_eq!(server.plays_on(1), Some(PARK));
            assert_eq!(server.saved.as_deref(), saved, "parked from {route:?}");
            assert_eq!(server.follow(&mut park, &[1]), Ok(0), "parked twice");
            assert_eq!(park.streams()[0].route, route);
            server.restore(park);
            assert_eq!(server.routes[&1], route);
            assert_eq!(server.saved.as_deref(), saved, "restored to {route:?}");
        }
    }

    #[test]
    fn a_stream_that_starts_later_is_parked_and_one_that_ended_is_left_alone() {
        let mut server = Server::new(&[]);
        let mut park = Park::new(PARK.into());
        server.follow(&mut park, &[1]).unwrap();
        // The server drops the entry with the stream, just before the registry drops the node.
        server.mirror.remove(&1);
        server.routes.remove(&1);
        assert_eq!(server.follow(&mut park, &[1, 2]), Ok(1));
        assert_eq!(server.plays_on(2), Some(PARK));
        server.follow(&mut park, &[2]).unwrap();
        server.restore(park);
        assert!(!server.routes.contains_key(&1), "wrote to a dead stream");
        assert_eq!(server.routes[&2], Route::default());
    }

    #[test]
    fn a_stream_that_is_no_longer_captured_gets_its_route_back() {
        let mut server = Server::new(&[]);
        let mut park = Park::new(PARK.into());
        server.follow(&mut park, &[1]).unwrap();
        server.follow(&mut park, &[]).unwrap();
        assert_eq!(server.routes[&1], Route::default());
        assert!(park.streams().is_empty());
    }

    /// WirePlumber restores a saved output after the stream was parked, or a user moves it.
    #[test]
    fn a_parked_stream_moved_by_someone_else_is_parked_again_and_goes_there_on_restore() {
        let moved = Route {
            object: meta("Spa:Id", "200"),
            node: None,
        };
        let mut server = Server::new(&[]);
        let mut park = Park::new(PARK.into());
        server.follow(&mut park, &[1]).unwrap();
        server.foreign(1, moved.clone());
        server.follow(&mut park, &[1]).unwrap();
        assert_eq!(server.plays_on(1), Some(PARK));
        server.restore(park);
        assert_eq!(server.routes[&1], moved);
    }

    #[test]
    fn a_program_that_keeps_moving_the_stream_wins() {
        let moved = Route {
            object: meta("Spa:Id", "100"),
            node: None,
        };
        let mut server = Server::new(&[]);
        let mut park = Park::new(PARK.into());
        server.follow(&mut park, &[1]).unwrap();
        let ended = (0..20).find(|_| {
            server.foreign(1, moved.clone());
            server.follow(&mut park, &[1]).is_err()
        });
        assert!(ended.is_some(), "two programs fight forever");
        server.restore(park);
        assert_eq!(server.routes[&1], moved);
    }

    /// A target that names no sink sends the stream to the default output, out loud.
    #[test]
    fn nothing_moves_before_the_sink_exists_and_losing_it_ends_parking() {
        let mut server = Server::new(&[]);
        let sink = server.sinks.remove(&30).unwrap();
        let mut park = Park::new(PARK.into());
        assert_eq!(server.follow(&mut park, &[1]), Ok(0));
        server.sinks.insert(30, sink);
        assert_eq!(server.follow(&mut park, &[1]), Ok(1));
        server.sinks.remove(&30);
        assert!(server.follow(&mut park, &[1]).is_err());
    }
}
