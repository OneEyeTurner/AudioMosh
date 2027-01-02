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

/// What every park sink's name starts with. A route to one is never the user's: it is an echo, or
/// what a crashed AudioMosh left behind.
pub(super) const SINK_NAME: &str = "audiomosh-park-";

/// How often another program may change one parked stream's `target.object` before AudioMosh gives
/// in. A move in a desktop mixer changes it once.
const MAX_MOVES: u8 = 8;

/// One value of the `default` metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub kind: Option<String>,
    pub value: String,
}

impl Meta {
    /// The types AudioMosh gives a `target.node`. pipewire-pulse and WirePlumber use `Spa:Id`, so
    /// these tell its own writes, and their late echoes, from the user's choice.
    const OWN: [&str; 2] = ["Spa:Int", "Spa:Long"];

    fn own(&self) -> bool {
        self.kind.as_deref().is_some_and(|k| Self::OWN.contains(&k))
    }

    /// The same value under a type of AudioMosh's that it does not have now.
    fn retyped(&self) -> Meta {
        let first = self.kind.as_deref() == Some(Self::OWN[0]);
        Meta {
            kind: Some(Self::OWN[usize::from(first)].into()),
            value: self.value.clone(),
        }
    }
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
    moves: u8,
}

/// The park sink's name and the streams on it.
pub(super) struct Park {
    sink: String,
    parked: BTreeMap<u32, Parked>,
    /// The registry has shown the sink.
    made: bool,
}

/// Brings `node`'s entry in `routes` to `to` and adds the writes that do the same on the server.
///
/// WirePlumber saves the output a write names, for the app's next stream, and forgets the saved
/// one on a write that names none. So the write that names the user's output goes last. A value
/// written twice is no event to WirePlumber, so an unchanged one goes out under another type.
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
        let node = match &to.node {
            Some(n) if now.object != to.object && now.node == to.node => Some(n.retyped()),
            n => n.clone(),
        };
        put(OBJECT, &mut now.object, &to.object);
        put(NODE, &mut now.node, &node);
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
            made: false,
        }
    }

    /// The sink's name.
    pub fn sink(&self) -> &str {
        &self.sink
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
                .map(|v| typed(Meta::OWN[0], v)),
        }
    }

    /// Adds to `out` the writes that park the `captured` streams that are not parked yet and let go
    /// of those no longer captured. A parked stream that someone else moved is parked again, and
    /// goes to their output on restore: WirePlumber restores a saved output just after a stream
    /// starts, and may do so after the stream is parked. Fails when the sink is gone, or when
    /// something keeps moving a stream. The writes in `out` are due even then.
    pub fn follow(
        &mut self,
        captured: &[AppInfo],
        routes: &mut Routes,
        sinks: &HashMap<u32, Sink>,
        out: &mut Vec<Write>,
    ) -> Result<(), String> {
        if !self.made(sinks) {
            return if self.made {
                Err("its silent output went away".into())
            } else {
                Ok(())
            };
        }
        self.made = true;
        let gone: Vec<u32> = self.parked.keys().copied().collect();
        for id in gone {
            if !captured.iter().any(|a| a.node == id) {
                self.release(id, routes, out);
            }
        }
        for app in captured {
            let id = app.node;
            let Some(p) = self.parked.get_mut(&id) else {
                let mut route = routes.get(&id).cloned().unwrap_or_default();
                route.object = route.object.filter(|o| !o.value.starts_with(SINK_NAME));
                write(id, &self.parking(&route, sinks), true, routes, out);
                let stream = ParkedStream {
                    app: app.clone(),
                    route,
                };
                self.parked.insert(id, Parked { stream, moves: 0 });
                continue;
            };
            // The server drops a stream's whole entry when the stream ends, and its id may be the
            // next stream's.
            let Some(now) = routes.get(&id) else {
                continue;
            };
            let route = &mut p.stream.route;
            if !now.node.as_ref().is_some_and(Meta::own) {
                route.node.clone_from(&now.node);
            }
            // The stream stays parked whatever its `target.node` says.
            let object = now.object.as_ref().map(|o| o.value.as_str());
            if object == Some(&self.sink) {
                continue;
            }
            if !object.is_some_and(|o| o.starts_with(SINK_NAME)) {
                route.object.clone_from(&now.object);
            }
            p.moves += 1;
            if p.moves > MAX_MOVES {
                return Err(format!("another program keeps moving {}", app.name));
            }
            let route = route.clone();
            write(id, &self.parking(&route, sinks), true, routes, out);
        }
        Ok(())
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
    use std::collections::VecDeque;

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
            let mut writes = vec![];
            let done = park.follow(&apps, &mut self.mirror, &self.sinks, &mut writes);
            let n = writes.len();
            self.apply(writes);
            done.map(|()| n)
        }

        /// One change of stream 1's metadata reaches the mirror. Returns AudioMosh's answer, which
        /// the server has yet to echo.
        fn event(
            &mut self,
            park: &mut Park,
            key: &str,
            value: Option<Meta>,
        ) -> Result<Vec<Write>, String> {
            let r = self.mirror.entry(1).or_default();
            *(if key == OBJECT {
                &mut r.object
            } else {
                &mut r.node
            }) = value;
            let mut out = vec![];
            park.follow(&[app(1)], &mut self.mirror, &self.sinks, &mut out)?;
            Ok(out)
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

    /// A mixer writes `target.node`, then `target.object`. The echoes of AudioMosh's answers come
    /// after both, and are neither moves nor the user's choice.
    #[test]
    fn a_mixers_move_counts_once_and_the_last_one_stands() {
        let mut server = Server::new(&[]);
        let mut park = Park::new(PARK.into());
        server.follow(&mut park, &[1]).unwrap();
        let outputs = [("10", "100"), ("20", "200")];
        for (i, (id, serial)) in outputs.into_iter().cycle().take(8).enumerate() {
            let user = Route {
                object: meta("Spa:Id", serial),
                node: meta("Spa:Id", id),
            };
            let mut echoes = VecDeque::new();
            for (key, value) in [(NODE, &user.node), (OBJECT, &user.object)] {
                let answer = server.event(&mut park, key, value.clone());
                echoes.extend(answer.unwrap_or_else(|e| panic!("move {i}: {e}")));
            }
            while let Some(w) = echoes.pop_front() {
                let answer = server.event(&mut park, w.key, w.value);
                echoes.extend(answer.unwrap_or_else(|e| panic!("echo of move {i}: {e}")));
            }
            assert_eq!(park.streams()[0].route, user, "move {i}");
            assert_eq!(
                server.mirror[&1].object.as_ref().unwrap().value,
                PARK,
                "move {i}"
            );
        }
        let last = Route {
            object: meta("Spa:Id", "100"),
            node: meta("Spa:Id", "10"),
        };
        assert!(server.event(&mut park, NODE, last.node.clone()).is_ok());
        assert!(
            server
                .event(&mut park, OBJECT, last.object.clone())
                .is_err()
        );
        assert_eq!(park.restore(&mut server.mirror), [], "wrote over the user");
        assert_eq!(server.mirror[&1], last);
    }

    /// A crashed AudioMosh leaves its dead sink's name, and the user's output beside it.
    #[test]
    fn a_dead_park_sink_is_no_route() {
        let stale = meta("Spa:String", "audiomosh-park-9-0");
        let node = meta("Spa:Int", "20");
        let mut server = Server::new(&[(
            1,
            Route {
                object: stale.clone(),
                node,
            },
        )]);
        let mut park = Park::new(PARK.into());
        server.follow(&mut park, &[1]).unwrap();
        assert_eq!(server.plays_on(1), Some(PARK));
        assert_eq!(server.saved.as_deref(), Some("headset"), "parked");
        // The name can also come late, as an echo or from another AudioMosh.
        let route = Route {
            object: stale,
            node: server.routes[&1].node.clone(),
        };
        server.foreign(1, route);
        server.follow(&mut park, &[1]).unwrap();
        assert_eq!(server.plays_on(1), Some(PARK));
        server.restore(park);
        let route = &server.routes[&1];
        assert_eq!(route.object, None);
        assert_eq!(route.node.as_ref().unwrap().value, HEADSET.to_string());
        assert_eq!(server.saved.as_deref(), Some("headset"), "restored");
    }

    /// WirePlumber writes a saved output to `target.node` alone, just after the stream starts.
    #[test]
    fn an_output_restored_while_parked_is_still_saved_after() {
        let mut server = Server::new(&[]);
        let mut park = Park::new(PARK.into());
        server.follow(&mut park, &[1]).unwrap();
        let mut route = server.routes[&1].clone();
        route.node = meta("Spa:Id", "20");
        server.foreign(1, route);
        server.follow(&mut park, &[1]).unwrap();
        server.restore(park);
        let route = &server.routes[&1];
        assert_eq!(route.object, None);
        assert_eq!(route.node.as_ref().unwrap().value, HEADSET.to_string());
        assert_eq!(server.saved.as_deref(), Some("headset"));
    }

    #[test]
    fn giving_up_on_one_stream_leaves_no_other_parked() {
        let mut server = Server::new(&[]);
        let mut park = Park::new(PARK.into());
        server.follow(&mut park, &[1, 2]).unwrap();
        let moved = Route {
            object: meta("Spa:Id", "100"),
            node: None,
        };
        for _ in 0..MAX_MOVES {
            server.foreign(2, moved.clone());
            server.follow(&mut park, &[1, 2]).unwrap();
        }
        // Stream 1 is let go in the same step that gives up on stream 2.
        server.foreign(2, moved.clone());
        assert!(server.follow(&mut park, &[2]).is_err());
        server.restore(park);
        assert_eq!(server.routes[&1], Route::default());
        assert_eq!(server.routes[&2], moved);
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
        let sink = server.sinks.remove(&30).unwrap();
        assert!(server.follow(&mut park, &[1]).is_err());
        server.restore(park);

        let mut park = Park::new(PARK.into());
        server.sinks.insert(30, sink);
        assert_eq!(server.follow(&mut park, &[]), Ok(0));
        server.sinks.remove(&30);
        assert!(server.follow(&mut park, &[]).is_err(), "no stream parked");
    }
}
