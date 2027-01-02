//! PipeWire capture.
//!
//! Apps: one AudioMosh capture stream that is never autoconnected, with [`SLOTS`] stereo slots of
//! input ports, and a link from each selected app's output ports to its own slot, matched by
//! channel. Each app keeps playing to its own sink. PipeWire applies an app stream's own volume
//! before its output ports, so the capture callback multiplies each slot by the inverse of its
//! app's volume, read from the node's `Props`, and mixes the slots. The link set follows the
//! registry as apps start and stop. Devices: a plain autoconnected stereo capture stream.

pub(super) mod park;

use super::gain;
use super::{AppInfo, CaptureError, CaptureTarget, Silence, selected};
use mosh_core::monitor::Refusal;
use park::{Meta, Park, Routes, Sink};
use pipewire as pw;
use pw::client::ClientChangeMask;
use pw::link::Link;
use pw::metadata::Metadata;
use pw::node::NodeChangeMask;
use pw::properties::properties;
use pw::spa::param::ParamType;
use pw::spa::param::audio::{AudioFormat, AudioInfoRaw};
use pw::spa::pod::{Object, Pod, Value, serialize::PodSerializer};
use pw::spa::utils::dict::DictRef;
use pw::spa::utils::result::AsyncSeq;
use pw::stream::StreamState;
use pw::types::ObjectType;
use rtrb::Producer;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) const APP_CLASS: &str = "Stream/Output/Audio";
const SOURCE_CLASS: &str = "Audio/Source";
const SINK_CLASS: &str = "Audio/Sink";

/// Stereo slots of the app capture stream. Each captured app stream gets one of its own, so its
/// volume can be undone apart from the others: PipeWire sums every link into an input port, and
/// no gain after that sum could undo two apps at different volumes.
const SLOTS: usize = 16;
/// The last slot. Apps past the first `SHARED` share it at gain 1, so their volume is not undone.
const SHARED: usize = SLOTS - 1;
/// Input channels of the app capture stream, `AUX0` to `AUX31`: slot `k` is `AUX(2k)` on the left
/// and `AUX(2k+1)` on the right.
const CHANNELS: usize = 2 * SLOTS;
/// The highest volume PipeWire's audioconvert applies when a stream does not set its own
/// `channelmix.max-volume`.
const MAX_VOLUME: f32 = 10.0;
/// The park sink's `priority.session` and `priority.driver`. WirePlumber makes the sink with the
/// highest priority the default and counts a sink without one, as most virtual sinks are, as -1.
const PARK_PRIORITY: &str = "-10000";
/// How long the server has to answer a request to silence or restore the apps.
const ANSWER: Duration = Duration::from_secs(2);
const NO_ANSWER: &str = "the PipeWire server did not answer in time";
const STOPPED: &str = "the capture has stopped";
/// The answers a request to silence waits for. The first two bring the globals, then the info of
/// those the watch bound: a capture that just opened knows its apps and a Discord share only
/// then. The third comes after the park sink, the last after the streams' moves.
const SILENCE_SYNCS: u8 = 4;
/// How many of them are left when the apps are parked.
const PARK_AT: u8 = 2;
/// How often the loop looks at its deadlines.
const TICK: Duration = Duration::from_millis(50);
/// How long a park sink outlives the last link to it. WirePlumber 0.5 pauses the media players
/// that it thinks still play to a sink that goes away, and learns of a removed link late.
const EMPTY: Duration = Duration::from_millis(100);
/// How long a park sink waits for its streams to leave, once the server has answered the restore.
const LEAVE: Duration = Duration::from_secs(1);
/// How long a park sink waits for that answer. A server that hangs would else get the restore and
/// the sink's end in one go, and WirePlumber 0.5 pause the players. So no sink outlives its restore
/// by more than `HUNG` and `LEAVE` together, 11 s, and a tick.
const HUNG: Duration = Duration::from_secs(10);

impl From<pw::Error> for CaptureError {
    fn from(e: pw::Error) -> Self {
        CaptureError::Backend(e.to_string())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Chan {
    Fl,
    Fr,
    Mono,
    /// `AUX0` and up: the capture stream's own input ports.
    Aux(u32),
    Other,
}

#[derive(Debug)]
struct Port {
    node: u32,
    out: bool,
    chan: Chan,
}

/// An app output stream, as its node info describes it.
struct Stream {
    client: Option<u32>,
    name: String,
    node_name: String,
    /// WirePlumber does not move it to another output.
    fixed: bool,
}

/// The process behind a PipeWire client.
struct Proc {
    pid: Option<u32>,
    binary: Option<String>,
    /// AudioMosh's own client, so none of its streams is an app.
    own: bool,
}

/// An app stream's own volume, from its node's `Props`: what its audioconvert multiplies the
/// samples by before its output ports. `channels` are in the order of `map`, which holds SPA
/// channel positions. pipewire-pulse and WirePlumber set `channelVolumes` and `mute` on streams,
/// and `volume` stays 1 unless the app sets it. audioconvert would apply `softVolumes` instead if
/// a client set them, which no standard client does on a stream, so they are not read. `min` and
/// `max` are the stream's `channelmix.min-volume` and `channelmix.max-volume`, which audioconvert
/// clamps every factor to.
#[derive(Clone, Debug, PartialEq)]
struct Volume {
    volume: f32,
    mute: bool,
    channels: Vec<f32>,
    map: Vec<u32>,
    min: f32,
    max: f32,
}

/// The elements of an array pod of 32-bit children of SPA type `ty`, in native byte order, or
/// `None` for any other pod. Read straight from the bytes, so a pod of an unexpected shape is
/// refused rather than handed to a decoder that may panic on it.
fn array32(pod: &Pod, ty: u32) -> Option<Vec<[u8; 4]>> {
    let bytes = pod.as_bytes();
    let word = |at: usize| Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    // The pod's size and type, then the array body: its children's size and type, and them.
    let (size, kind) = (word(0)? as usize, word(4)?);
    if kind != pw::spa::sys::SPA_TYPE_Array || word(8)? != 4 || word(12)? != ty {
        return None;
    }
    Some(
        bytes
            .get(16..size.checked_add(8)?)?
            .as_chunks::<4>()
            .0
            .to_vec(),
    )
}

/// `channelmix.min-volume` and `channelmix.max-volume` from a `Props` param's `params`, a struct
/// of names and values.
fn volume_range(params: &Pod) -> (f32, f32) {
    let (mut min, mut max) = (0.0, MAX_VOLUME);
    let Ok(params) = params.as_struct() else {
        return (min, max);
    };
    let mut fields = params.fields();
    while let (Some(name), Some(value)) = (fields.next(), fields.next()) {
        let (Ok(Some(name)), Ok(value)) = (name.get_string_raw(), value.get_float()) else {
            continue;
        };
        match name.to_bytes() {
            b"channelmix.min-volume" => min = value,
            b"channelmix.max-volume" => max = value,
            _ => {}
        }
    }
    (min, max)
}

impl Volume {
    /// The volume in a `Props` param, or `None` when it carries no volume at all. Only the keys
    /// it needs are read, each checked for its type.
    fn parse(pod: &Pod) -> Option<Volume> {
        use pw::spa::sys::{
            SPA_PROP_channelMap, SPA_PROP_channelVolumes, SPA_PROP_mute, SPA_PROP_params,
            SPA_PROP_volume, SPA_TYPE_Float, SPA_TYPE_Id,
        };
        let obj = pod.as_object().ok()?;
        let prop = |key| obj.find_prop(pw::spa::utils::Id(key)).map(|p| p.value());
        let volume = prop(SPA_PROP_volume).and_then(|v| v.get_float().ok());
        let mute = prop(SPA_PROP_mute).and_then(|v| v.get_bool().ok());
        let channels = prop(SPA_PROP_channelVolumes)
            .and_then(|v| array32(v, SPA_TYPE_Float))
            .map(|c| c.into_iter().map(f32::from_ne_bytes).collect::<Vec<_>>());
        if volume.is_none() && mute.is_none() && channels.is_none() {
            return None;
        }
        let map = prop(SPA_PROP_channelMap)
            .and_then(|v| array32(v, SPA_TYPE_Id))
            .map(|m| m.into_iter().map(u32::from_ne_bytes).collect())
            .unwrap_or_default();
        let (min, max) = prop(SPA_PROP_params).map_or((0.0, MAX_VOLUME), volume_range);
        Some(Volume {
            volume: volume.unwrap_or(1.0),
            mute: mute.unwrap_or(false),
            channels: channels.unwrap_or_default(),
            map,
            min,
            max,
        })
    }

    /// The factor applied to the channel at SPA position `chan`. A mono stream's one channel
    /// feeds both sides. Without a usable map the volumes go by position, left first.
    fn factor(&self, chan: u32) -> f32 {
        let c = &self.channels;
        if c.len() == self.map.len() {
            let at = |want| self.map.iter().position(|&m| m == want);
            if let Some(i) = at(chan).or_else(|| at(pw::spa::sys::SPA_AUDIO_CHANNEL_MONO)) {
                return c[i];
            }
        }
        match c.len() {
            0 => 1.0,
            1 => c[0],
            _ => c[usize::from(chan == pw::spa::sys::SPA_AUDIO_CHANNEL_FR)],
        }
    }

    /// The gains that undo this volume on the left and right of the app's slot. Each factor is
    /// clamped the way audioconvert clamps it (`fmaxf`, then `fminf`), so a NaN becomes `min`:
    /// silence by default, as in PipeWire.
    fn undo(&self) -> (f32, f32) {
        if self.mute {
            return (0.0, 0.0);
        }
        let clamp = |x: f32| x.max(self.min).min(self.max);
        let side = |chan| gain::undo(clamp(self.volume) * clamp(self.factor(chan)));
        (
            side(pw::spa::sys::SPA_AUDIO_CHANNEL_FL),
            side(pw::spa::sys::SPA_AUDIO_CHANNEL_FR),
        )
    }
}

/// Mirror of the registry objects capture cares about.
#[derive(Default)]
pub(crate) struct Graph {
    streams: BTreeMap<u32, Stream>,
    /// App streams' own volumes, by node, once their `Props` have arrived. Only a capture
    /// subscribes to them.
    volumes: HashMap<u32, Volume>,
    clients: HashMap<u32, Proc>,
    sources: BTreeMap<u32, String>,
    ports: HashMap<u32, Port>,
    own_name: String,
    own: Option<u32>,
    own_pid: u32,
    /// AudioMosh's own executable name, as libpipewire reports it in `application.process.binary`.
    own_binary: Option<String>,
    /// Discord's screen share with audio makes one `discord_capture` node per output stream.
    discord_capture: BTreeSet<u32>,
    /// Outputs, by node.
    sinks: HashMap<u32, Sink>,
    /// The session manager's `default` metadata and its global id. Only a capture binds it.
    metadata: Option<(u32, Rc<Metadata>)>,
    /// Mirror of the streams' routes in `metadata`.
    routes: Routes,
    /// The nodes each link joins: the one that plays and the one it feeds.
    feeds: HashMap<u32, (u32, u32)>,
    /// Whether an output is a Bluetooth one, by node. A virtual output, which plays on into one
    /// this does not follow, is left out. Only [`own_output_wireless`] binds outputs for it.
    wireless: HashMap<u32, bool>,
}

impl Graph {
    /// Records a registry global. Returns true when the object's info props are needed too: no
    /// global carries a process id, a binary or a link group, only client and node info do.
    fn add(&mut self, id: u32, ty: &ObjectType, props: &DictRef) -> bool {
        match ty {
            ObjectType::Client => return true,
            ObjectType::Node => {
                let node_name = props.get("node.name").unwrap_or_default().to_owned();
                if node_name == "discord_capture" {
                    self.discord_capture.insert(id);
                }
                match props.get("media.class") {
                    Some(APP_CLASS) => return true,
                    Some(SOURCE_CLASS) => {
                        self.sources.insert(id, node_name);
                    }
                    Some(SINK_CLASS) => {
                        let serial = props.get("object.serial").map(str::to_owned);
                        let name = node_name;
                        self.sinks.insert(id, Sink { serial, name });
                    }
                    _ if !self.own_name.is_empty() && node_name == self.own_name => {
                        self.own = Some(id)
                    }
                    _ => {}
                }
            }
            ObjectType::Port => {
                let (Some(node), Some(dir)) = (
                    props.get("node.id").and_then(|n| n.parse().ok()),
                    props.get("port.direction"),
                ) else {
                    return false;
                };
                let chan = match props.get("audio.channel") {
                    Some("FL") => Chan::Fl,
                    Some("FR") => Chan::Fr,
                    Some("MONO") => Chan::Mono,
                    Some(c) => c
                        .strip_prefix("AUX")
                        .and_then(|n| n.parse().ok())
                        .map_or(Chan::Other, Chan::Aux),
                    None => Chan::Other,
                };
                self.ports.insert(
                    id,
                    Port {
                        node,
                        out: dir == "out",
                        chan,
                    },
                );
            }
            ObjectType::Link => {
                let node = |key| props.get(key)?.parse().ok();
                if let (Some(from), Some(to)) = (node("link.output.node"), node("link.input.node"))
                {
                    self.feeds.insert(id, (from, to));
                }
            }
            _ => {}
        }
        false
    }

    /// Records a client's info props. A native client's pid is its socket pid, which the server
    /// reads from the socket. pipewire-pulse connects on behalf of its own clients, so their
    /// socket pid is pipewire-pulse's, and the pid the pulse client reports is the only one there
    /// is. Every other prop, `client.api` included, is what the client says about itself: a
    /// native client can claim to be a pulse client and report any pid. That is a courtesy, not a
    /// security boundary.
    ///
    /// The client is AudioMosh's own when its socket pid is `own_pid`, or when it reports both
    /// `own_pid` and AudioMosh's binary. Inside a pid namespace the server reads AudioMosh's host
    /// pid from the socket, and only the reported pid is the one AudioMosh knows. A Proton or
    /// Flatpak app can report the same small namespace pid, so the binary must match too. A
    /// foreign client that reports both, by spoofing, is hidden.
    fn client_info(&mut self, id: u32, props: &DictRef) {
        let pid = |key| -> Option<u32> { props.get(key)?.parse().ok() };
        let (socket, reported) = (pid("pipewire.sec.pid"), pid("application.process.id"));
        let pulse = props.get("client.api") == Some("pipewire-pulse");
        self.clients.insert(
            id,
            Proc {
                pid: if pulse { reported } else { socket },
                binary: props.get("application.process.binary").map(str::to_owned),
                own: socket == Some(self.own_pid)
                    || (reported == Some(self.own_pid)
                        && self.own_binary.is_some()
                        && props.get("application.process.binary") == self.own_binary.as_deref()),
            },
        );
    }

    /// Records an app stream's info props. A stream in a link group plays out what its sink half
    /// receives (loopback, filter-chain, echo-cancel, combine-stream). It is no app: capturing
    /// it would capture every app routed to that sink a second time.
    fn node_info(&mut self, id: u32, props: &DictRef) {
        if props.get("node.link-group").is_some() {
            return;
        }
        let node_name = props.get("node.name").unwrap_or_default().to_owned();
        let name = props
            .get("application.name")
            .unwrap_or(&node_name)
            .to_owned();
        let client = props.get("client.id").and_then(|c| c.parse().ok());
        let is = |key| matches!(props.get(key), Some("true" | "1"));
        self.streams.insert(
            id,
            Stream {
                client,
                name,
                node_name,
                fixed: is("node.dont-reconnect") || !is("node.autoconnect"),
            },
        );
    }

    /// Records an output's info props.
    fn sink_info(&mut self, id: u32, props: &DictRef) {
        let api = props.get("device.api");
        if api == Some("bluez5")
            || props.get("device.bus") == Some("bluetooth")
            || props.iter().any(|(key, _)| key.starts_with("api.bluez5."))
        {
            self.wireless.insert(id, true);
        } else if api.is_some() {
            self.wireless.insert(id, false);
        }
    }

    /// Whether AudioMosh's own sound goes to a Bluetooth output: `None` while none of its streams
    /// is linked to one that tells.
    fn own_wireless(&self) -> Option<bool> {
        let own = |node: &u32| {
            let client = self.streams.get(node).and_then(|s| s.client);
            client.is_some_and(|c| self.clients.get(&c).is_some_and(|p| p.own))
        };
        self.feeds
            .values()
            .filter(|(from, _)| own(from))
            .filter_map(|(_, to)| self.wireless.get(to).copied())
            .reduce(|a, b| a || b)
    }

    /// Records a change of the `default` metadata. No key means that all of `subject`'s are gone.
    fn metadata_changed(&mut self, subject: u32, key: Option<&str>, value: Option<Meta>) {
        match key {
            None => {
                self.routes.remove(&subject);
            }
            Some(park::OBJECT) => self.routes.entry(subject).or_default().object = value,
            Some(park::NODE) => self.routes.entry(subject).or_default().node = value,
            Some(_) => {}
        }
    }

    /// App streams whose node info and client info have both arrived, AudioMosh's own left out.
    /// Until both arrive a stream is no app, so AudioMosh's own playback never passes for a
    /// foreign app while its pids are unknown.
    pub(crate) fn apps(&self) -> Vec<AppInfo> {
        self.streams
            .iter()
            .filter_map(|(&node, s)| {
                let p = self.clients.get(&s.client?).filter(|p| !p.own)?;
                Some(AppInfo {
                    node,
                    name: s.name.clone(),
                    node_name: s.node_name.clone(),
                    binary: p.binary.clone(),
                    pid: p.pid,
                })
            })
            .collect()
    }

    /// Records an app stream's `Props`. Returns true when its volume changed.
    fn props(&mut self, id: u32, pod: &Pod) -> bool {
        let Some(v) = Volume::parse(pod) else {
            return false;
        };
        self.volumes.insert(id, v.clone()) != Some(v)
    }

    /// Why the `captured` apps cannot be silenced now, if they cannot. Discord's nodes link to
    /// parked streams too, so its viewers would hear the app and AudioMosh's copy of it.
    fn blocked(&self, captured: &[AppInfo]) -> Option<Refusal> {
        if !self.discord_capture.is_empty() {
            return Some(Refusal::DiscordShare);
        }
        if let Some(fixed) = captured.iter().find(|a| self.streams[&a.node].fixed) {
            return Some(Refusal::Fixed(fixed.name.clone()));
        }
        let missing = self.metadata.is_none();
        missing.then(|| "no session manager is running".into())
    }

    fn remove(&mut self, id: u32) {
        self.streams.remove(&id);
        self.volumes.remove(&id);
        self.clients.remove(&id);
        self.sources.remove(&id);
        self.ports.remove(&id);
        self.discord_capture.remove(&id);
        self.sinks.remove(&id);
        self.routes.remove(&id);
        self.feeds.remove(&id);
        self.wireless.remove(&id);
        if self.metadata.as_ref().is_some_and(|m| m.0 == id) {
            self.metadata = None;
            self.routes.clear();
        }
        if self.own == Some(id) {
            self.own = None;
        }
    }
}

/// Which stereo slot of the capture stream each captured app stream feeds. An app keeps its slot
/// while it is captured, so a change of its volume moves only a gain, never a link. A freed slot
/// goes to the back of the line: a new app takes it only after the other free slots, so it does
/// not meet the last audio of the app that left. Apps past the free slots share [`SHARED`], and
/// move to a slot of their own once one is free.
#[derive(Debug)]
struct Slots {
    of: BTreeMap<u32, usize>,
    free: VecDeque<usize>,
}

impl Default for Slots {
    fn default() -> Self {
        Slots {
            of: BTreeMap::new(),
            free: (0..SHARED).collect(),
        }
    }
}

impl Slots {
    /// Gives each of `nodes` a slot, keeps the slots of nodes that stay, and frees the rest. New
    /// and shared nodes take only slots that were free before this call, since a slot freed now
    /// may still have its old links on the server.
    fn assign(&mut self, nodes: &[u32]) {
        let gone: Vec<u32> = self
            .of
            .keys()
            .filter(|n| !nodes.contains(n))
            .copied()
            .collect();
        let freed: Vec<usize> = gone
            .iter()
            .map(|n| self.of.remove(n).expect("key came from of"))
            .filter(|&slot| slot != SHARED)
            .collect();
        for &n in nodes {
            if self.of.get(&n).is_none_or(|&slot| slot == SHARED) {
                let slot = self.free.pop_front().unwrap_or(SHARED);
                self.of.insert(n, slot);
            }
        }
        self.free.extend(freed);
    }
}

/// The gain of each capture channel. Each app's slot undoes its volume, or passes it at 1 while
/// its `Props` are unknown, so it is never louder than the app plays. The shared slot is at 1 and
/// unused slots are at 0.
fn slot_gains(slots: &Slots, volumes: &HashMap<u32, Volume>) -> [f32; CHANNELS] {
    let mut gains = [0.0; CHANNELS];
    for (node, &slot) in &slots.of {
        let (l, r) = match volumes.get(node) {
            Some(v) if slot != SHARED => v.undo(),
            _ => (1.0, 1.0),
        };
        gains[2 * slot] = l;
        gains[2 * slot + 1] = r;
    }
    gains
}

/// The gains of [`slot_gains`]. The capture thread's loop writes them and the real-time callback
/// reads them.
type Gains = gain::Gains<CHANNELS>;

/// Output ports of the nodes in `slots` paired with the input ports of their slot on `own`: FL to
/// the slot's left, FR to its right, and a mono port to both. Other channels (surround) are not
/// captured.
// shortcut: stereo only, upgrade when a surround app must be downmixed rather than skipped.
fn wanted_links(g: &Graph, slots: &Slots, own: u32) -> BTreeSet<(u32, u32)> {
    let input = |ch: usize| {
        g.ports
            .iter()
            .find(|(_, p)| p.node == own && !p.out && p.chan == Chan::Aux(ch as u32))
            .map(|(id, _)| *id)
    };
    let mut want = BTreeSet::new();
    for (&id, p) in g.ports.iter().filter(|(_, p)| p.out) {
        let Some(&slot) = slots.of.get(&p.node) else {
            continue;
        };
        let (l, r) = (input(2 * slot), input(2 * slot + 1));
        let dests: &[Option<u32>] = match p.chan {
            Chan::Fl => &[l],
            Chan::Fr => &[r],
            Chan::Mono => &[l, r],
            Chan::Aux(_) | Chan::Other => &[],
        };
        want.extend(dests.iter().flatten().map(|&d| (id, d)));
    }
    want
}

/// What the callers asked for and what the loop last answered. A caller knows that `now` is about
/// its own request once the numbers match.
struct Answers {
    asked: u64,
    answered: u64,
    now: Silence,
    /// What [`Capture::discord_share`](super::Capture::discord_share) reads.
    discord_share: bool,
}

/// A request to silence (`on`) or restore the apps that the server has yet to answer.
struct Request {
    id: u64,
    on: bool,
    /// The answers it still waits for.
    syncs: u8,
    /// The sync whose answer comes next.
    seq: Option<AsyncSeq>,
    until: Instant,
}

/// A park sink whose streams were told to leave.
struct Leaving {
    name: String,
    sink: pw::node::Node,
    /// The sync sent after the restore, until the server answers it.
    restore: Option<AsyncSeq>,
    /// Since when nothing plays to it.
    empty: Option<Instant>,
    /// When it goes whatever plays to it.
    until: Instant,
}

struct State {
    graph: Graph,
    slots: Slots,
    gains: Arc<Gains>,
    // Declared before `core`: proxies go before the connection they belong to.
    links: HashMap<(u32, u32), Link>,
    /// The plan and the sink itself, while the captured apps are silenced.
    park: Option<(Park, pw::node::Node)>,
    leaving: Vec<Leaving>,
    request: Option<Request>,
    /// The loop is about to return, so nothing may be silenced any more.
    ended: bool,
    /// What [`Capture::silence`](super::Capture::silence) reads.
    answers: Arc<Mutex<Answers>>,
    core: pw::core::CoreRc,
    target: CaptureTarget,
}

impl State {
    /// Brings the slots, their gains and the live links in line with the registry. The gains go
    /// first, so a new link never delivers at the gain of the slot's last app. Errors are
    /// ignored: the next registry event retries.
    fn sync(&mut self) {
        self.answers.lock().unwrap().discord_share = !self.graph.discord_capture.is_empty();
        self.sync_park();
        let Some(own) = self.graph.own else { return };
        let apps = self.graph.apps();
        self.slots
            .assign(&selected(&apps, &self.target, self.graph.own_pid));
        self.gains
            .store(&slot_gains(&self.slots, &self.graph.volumes));
        let want = wanted_links(&self.graph, &self.slots, own);
        let stale: Vec<_> = self
            .links
            .keys()
            .filter(|k| !want.contains(k))
            .copied()
            .collect();
        for key in stale {
            let link = self.links.remove(&key).expect("key came from links");
            // A link whose port vanished is already gone on the server.
            if self.graph.ports.contains_key(&key.0) && self.graph.ports.contains_key(&key.1) {
                let _ = self.core.destroy_object(link);
            }
        }
        for key in want {
            if self.links.contains_key(&key) {
                continue;
            }
            let props = properties! {
                "link.output.port" => key.0.to_string(),
                "link.input.port" => key.1.to_string(),
            };
            if let Ok(link) = self.core.create_object::<Link>("link-factory", &props) {
                self.links.insert(key, link);
            }
        }
    }

    fn clear(&mut self) {
        for (_, link) in self.links.drain() {
            let _ = self.core.destroy_object(link);
        }
    }

    fn captured(&self) -> Vec<AppInfo> {
        let mut apps = self.graph.apps();
        let ids = selected(&apps, &self.target, self.graph.own_pid);
        apps.retain(|a| ids.contains(&a.node));
        apps
    }

    /// Starts on a request, which takes the place of one still unanswered.
    fn ask(&mut self, id: u64, on: bool) {
        if self.ended {
            // `end` has restored the apps, and nobody would undo another silence.
            self.answers.lock().unwrap().answered = id;
            return;
        }
        if !on {
            self.unpark(None);
            self.now(Silence::Off(None));
        }
        self.request = Some(Request {
            id,
            on,
            syncs: if on { SILENCE_SYNCS } else { 1 },
            seq: None,
            until: Instant::now() + ANSWER,
        });
        self.sync_request();
    }

    fn sync_request(&mut self) {
        if let Some(r) = &mut self.request {
            // A sync that cannot be sent gets no answer, and the deadline reports that.
            r.seq = self.core.sync(0).ok();
        }
    }

    /// The server has answered sync `seq`.
    fn done(&mut self, seq: AsyncSeq) {
        if let Some(l) = self.leaving.iter_mut().find(|l| l.restore == Some(seq)) {
            l.restore = None;
            l.until = Instant::now() + LEAVE;
            return;
        }
        let Some(r) = self.request.as_mut().filter(|r| r.seq == Some(seq)) else {
            return;
        };
        r.syncs -= 1;
        let (on, left) = (r.on, r.syncs);
        if on && left == PARK_AT {
            if let Err(why) = self.park() {
                self.now(Silence::Off(Some(why)));
                self.answer();
                return;
            }
        } else if on && left < PARK_AT {
            self.check_sink();
        }
        if left == 0 {
            self.answer();
        } else {
            self.sync_request();
        }
    }

    fn now(&self, now: Silence) {
        self.answers.lock().unwrap().now = now;
    }

    /// Lets the caller see what came of the request.
    fn answer(&mut self) {
        if let Some(r) = self.request.take() {
            self.answers.lock().unwrap().answered = r.id;
        }
    }

    /// Ends a request the server did not answer in time, and destroys the sinks that have emptied.
    fn tick(&mut self) {
        let now = Instant::now();
        if let Some(r) = self.request.as_ref().filter(|r| now >= r.until) {
            if r.on {
                // The server may still come round: it must not leave the apps silent then.
                self.unpark(None);
                self.now(Silence::Off(Some(NO_ANSWER.into())));
            } else {
                self.now(Silence::Stuck);
            }
            self.answer();
        }
        for mut l in std::mem::take(&mut self.leaving) {
            if l.restore.is_some() && now < l.until {
                self.leaving.push(l);
                continue;
            }
            let mut sinks = self.graph.sinks.iter();
            let node = sinks.find(|(_, s)| s.name == l.name).map(|(id, _)| id);
            let played = node.is_some_and(|id| self.graph.feeds.values().any(|(_, to)| to == id));
            let empty = l.empty.filter(|_| !played).unwrap_or(now);
            l.empty = (!played).then_some(empty);
            if now >= empty + EMPTY || now >= l.until {
                let _ = self.core.destroy_object(l.sink);
            } else {
                self.leaving.push(l);
            }
        }
    }

    /// Gives the apps back, and refuses every request from now on.
    fn end(&mut self) {
        self.ended = true;
        self.unpark(Some(STOPPED.into()));
        self.now(Silence::Off(Some(STOPPED.into())));
        self.answer();
    }

    /// Silences the captured apps, or says why it cannot. Changes nothing when they are silenced.
    /// The sink has no `object.linger`, so it dies with this connection.
    fn park(&mut self) -> Result<(), Refusal> {
        if self.park.is_some() {
            return Ok(());
        }
        if !matches!(self.target, CaptureTarget::Apps(_)) {
            return Err("it is not a share of apps".into());
        }
        if let Some(why) = self.graph.blocked(&self.captured()) {
            return Err(why);
        }
        // Random, because a crash leaves its sink's name on the streams, and a later sink of that
        // name would silence them.
        let name = format!(
            "{}{}-{:016x}",
            park::SINK_NAME,
            self.graph.own_pid,
            RandomState::new().hash_one(())
        );
        let sink = self.core.create_object(
            "adapter",
            &properties! {
                "factory.name" => "support.null-audio-sink",
                "media.class" => SINK_CLASS,
                "node.name" => name.as_str(),
                "node.description" => "AudioMosh (silenced player)",
                "audio.position" => "[FL FR]",
                "priority.session" => PARK_PRIORITY,
                "priority.driver" => PARK_PRIORITY,
            },
        );
        let sink = sink.map_err(|e| Refusal::Other(e.to_string()))?;
        self.park = Some((Park::new(name), sink));
        // The streams move once the registry shows the sink.
        self.sync_park();
        Ok(())
    }

    fn sync_park(&mut self) {
        if self.park.is_none() {
            return;
        }
        let captured = self.captured();
        let blocked = self.graph.blocked(&captured);
        let (park, _) = self.park.as_mut().expect("checked above");
        let g = &mut self.graph;
        let mut writes = vec![];
        let plan = match blocked {
            Some(why) => Err(why),
            None => park
                .follow(&captured, &mut g.routes, &g.sinks, &mut writes)
                .map_err(Refusal::Other),
        };
        if plan.is_ok() {
            let streams = park.streams();
            self.now(Silence::On(streams));
        }
        self.write(&writes);
        if let Err(why) = plan {
            self.unpark(Some(why));
        }
    }

    /// Gives every parked stream its own route back. The sink goes once they have left it.
    fn unpark(&mut self, why: Option<Refusal>) {
        let Some((park, sink)) = self.park.take() else {
            return;
        };
        let name = park.sink().to_owned();
        let writes = park.restore(&mut self.graph.routes);
        self.write(&writes);
        if self.graph.metadata.is_some() {
            let restore = self.core.sync(0).ok();
            let wait = if restore.is_some() { HUNG } else { LEAVE };
            self.leaving.push(Leaving {
                name,
                sink,
                restore,
                empty: None,
                until: Instant::now() + wait,
            });
        } else {
            // No session manager is there to move the streams, or to pause their players.
            let _ = self.core.destroy_object(sink);
        }
        self.now(Silence::Off(why));
    }

    fn write(&self, writes: &[park::Write]) {
        let Some((_, metadata)) = &self.graph.metadata else {
            return;
        };
        for w in writes {
            let (kind, value) = match &w.value {
                Some(m) => (m.kind.as_deref(), Some(m.value.as_str())),
                None => (None, None),
            };
            metadata.set_property(w.node, w.key, kind, value);
        }
    }

    /// Ends silencing when the server answered but never made the sink.
    fn check_sink(&mut self) {
        if let Some((park, _)) = &self.park
            && !park.made(&self.graph.sinks)
        {
            self.unpark(Some("PipeWire made no silent output".into()));
        }
    }
}

/// True for the core errors libpipewire raises when it drops the connection: a hangup, a reset,
/// a message it cannot parse, or no memory to read one. The server sends core errors too, such
/// as ENOENT for an unknown resource, and those leave the connection up.
fn connection_lost(id: u32, res: i32) -> bool {
    id == pw::core::PW_ID_CORE
        && [libc::EPIPE, libc::ECONNRESET, libc::EPROTO, libc::ENOMEM].contains(&-res)
}

/// A connection to the PipeWire server. When the connection drops it marks itself dead and
/// quits its loop, so nothing waits on it forever.
pub(crate) struct Conn {
    _on_error: pw::core::Listener,
    pub(crate) core: pw::core::CoreRc,
    mainloop: pw::main_loop::MainLoopRc,
    dead: Rc<Cell<bool>>,
}

impl Conn {
    pub(crate) fn new() -> Result<Self, pw::Error> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context.connect_rc(None)?;
        let dead = Rc::new(Cell::new(false));
        let on_error = core
            .add_listener_local()
            .error({
                let (dead, mainloop) = (dead.clone(), mainloop.clone());
                move |id, _, res, _| {
                    // No reply or event will come again.
                    if connection_lost(id, res) {
                        dead.set(true);
                        mainloop.quit();
                    }
                }
            })
            .register();
        Ok(Conn {
            _on_error: on_error,
            core,
            mainloop,
            dead,
        })
    }

    /// Waits until the server has answered everything sent so far.
    pub(crate) fn roundtrip(&self) -> Result<(), CaptureError> {
        self.sync(None)
    }

    /// As [`roundtrip`](Self::roundtrip), but gives up after `limit`.
    pub(crate) fn roundtrip_within(&self, limit: std::time::Duration) -> Result<(), CaptureError> {
        self.sync(Some(limit))
    }

    fn sync(&self, limit: Option<std::time::Duration>) -> Result<(), CaptureError> {
        let done = Rc::new(Cell::new(false));
        let late = Rc::new(Cell::new(false));
        let pending = self.core.sync(0)?;
        let _listener = self
            .core
            .add_listener_local()
            .done({
                let (done, mainloop) = (done.clone(), self.mainloop.clone());
                move |id, seq| {
                    if id == pw::core::PW_ID_CORE && seq == pending {
                        done.set(true);
                        mainloop.quit();
                    }
                }
            })
            .register();
        let timer = self.mainloop.loop_().add_timer({
            let (late, mainloop) = (late.clone(), self.mainloop.clone());
            move |_| {
                late.set(true);
                mainloop.quit();
            }
        });
        if limit.is_some() {
            let _ = timer.update_timer(limit, None);
        }
        while !done.get() && !self.dead.get() && !late.get() {
            self.mainloop.run();
        }
        if self.dead.get() {
            return Err(CaptureError::Backend(
                "the PipeWire server went away".into(),
            ));
        }
        if !done.get() {
            return Err(CaptureError::Backend(
                "the PipeWire server did not answer in time".into(),
            ));
        }
        Ok(())
    }
}

/// What a registry watch feeds: the graph, and a hook run after each change.
pub(crate) trait Mirror {
    /// Whether the watch subscribes to each app stream's `Props`, for its volume, and binds the
    /// `default` metadata, for its route.
    const PROPS: bool = false;
    /// Whether the watch reads each output's info props, which name its bus.
    const OUTPUTS: bool = false;
    fn graph(&mut self) -> &mut Graph;
    fn changed(&mut self) {}
}

impl Mirror for Graph {
    fn graph(&mut self) -> &mut Graph {
        self
    }
}

/// A graph that knows its outputs' buses too.
#[derive(Default)]
struct WithOutputs(Graph);

impl Mirror for WithOutputs {
    const OUTPUTS: bool = true;
    fn graph(&mut self) -> &mut Graph {
        &mut self.0
    }
}

impl Mirror for State {
    const PROPS: bool = true;
    fn graph(&mut self) -> &mut Graph {
        &mut self.graph
    }
    fn changed(&mut self) {
        self.sync();
    }
}

/// An info callback that feeds the props to `f`, then runs the change hook. Callers pass `None`
/// when the event did not change the props: its dict is then empty, not the object's props.
fn on_info<S: Mirror + 'static>(
    state: &Rc<RefCell<S>>,
    id: u32,
    f: fn(&mut Graph, u32, &DictRef),
) -> impl Fn(Option<&DictRef>) + 'static {
    let state = state.clone();
    move |props| {
        if let Some(props) = props {
            let mut s = state.borrow_mut();
            f(s.graph(), id, props);
            s.changed();
        }
    }
}

/// Feeds every registry global and removal into `state`, binds the objects whose info props
/// it needs and feeds those too. Dropping the result stops every update.
pub(crate) fn watch<S: Mirror + 'static>(
    core: &pw::core::CoreRc,
    state: &Rc<RefCell<S>>,
) -> Result<(pw::registry::Listener, pw::registry::RegistryRc), pw::Error> {
    let registry = core.get_registry_rc()?;
    // Each bound proxy with its listener, kept until its global goes.
    let bound: Rc<RefCell<HashMap<u32, Box<dyn Any>>>> = Rc::default();
    let listener = registry
        .add_listener_local()
        .global({
            let (state, bound, registry) = (state.clone(), bound.clone(), registry.clone());
            move |g| {
                let Some(props) = g.props else { return };
                if S::PROPS
                    && g.type_ == ObjectType::Metadata
                    && props.get("metadata.name") == Some("default")
                    && let Ok(m) = registry.bind::<Metadata, _>(g)
                {
                    let m = Rc::new(m);
                    let l = m.add_listener_local().property({
                        let state = state.clone();
                        move |subject, key, kind, value| {
                            let value = value.map(|v| Meta {
                                kind: kind.map(str::to_owned),
                                value: v.to_owned(),
                            });
                            let mut s = state.borrow_mut();
                            s.graph().metadata_changed(subject, key, value);
                            s.changed();
                            0
                        }
                    });
                    let l = l.register();
                    bound.borrow_mut().insert(g.id, Box::new((l, m.clone())));
                    state.borrow_mut().graph().metadata = Some((g.id, m));
                    return;
                }
                let output = S::OUTPUTS
                    && g.type_ == ObjectType::Node
                    && props.get("media.class") == Some(SINK_CLASS);
                if !state.borrow_mut().graph().add(g.id, &g.type_, props) && !output {
                    state.borrow_mut().changed();
                    return;
                }
                let kept: Option<Box<dyn Any>> = if g.type_ == ObjectType::Client {
                    registry.bind::<pw::client::Client, _>(g).ok().map(|c| {
                        let feed = on_info(&state, g.id, Graph::client_info);
                        let l = c.add_listener_local().info(move |i| {
                            let changed = i.change_mask().contains(ClientChangeMask::PROPS);
                            feed(i.props().filter(|_| changed))
                        });
                        Box::new((l.register(), c)) as _
                    })
                } else {
                    registry.bind::<pw::node::Node, _>(g).ok().map(|n| {
                        let read = if output {
                            Graph::sink_info
                        } else {
                            Graph::node_info
                        };
                        let feed = on_info(&state, g.id, read);
                        let mut l = n.add_listener_local().info(move |i| {
                            let changed = i.change_mask().contains(NodeChangeMask::PROPS);
                            feed(i.props().filter(|_| changed))
                        });
                        if S::PROPS {
                            let (state, id) = (state.clone(), g.id);
                            l = l.param(move |_, _, _, _, pod| {
                                let mut s = state.borrow_mut();
                                if pod.is_some_and(|pod| s.graph().props(id, pod)) {
                                    s.changed();
                                }
                            });
                        }
                        let l = l.register();
                        if S::PROPS {
                            // The server sends the current `Props` now, then each change.
                            n.subscribe_params(&[ParamType::Props]);
                        }
                        Box::new((l, n)) as _
                    })
                };
                if let Some(kept) = kept {
                    bound.borrow_mut().insert(g.id, kept);
                }
            }
        })
        .global_remove({
            let state = state.clone();
            move |id| {
                bound.borrow_mut().remove(&id);
                let mut s = state.borrow_mut();
                s.graph().remove(id);
                s.changed();
            }
        })
        .register();
    Ok((listener, registry))
}

/// The name libpipewire reports as `application.process.binary` for every client this process
/// opens. It is read from libpipewire's own cache, so it still matches after the executable is
/// replaced on disk, when `/proc/self/exe` would say "(deleted)".
fn own_binary() -> Option<String> {
    // SAFETY: pw_get_prgname returns null or a pointer to libpipewire's static, NUL-terminated
    // program name, which lives for the whole process.
    let name = unsafe { pw::sys::pw_get_prgname() };
    if name.is_null() {
        return None;
    }
    // SAFETY: non-null, NUL-terminated and static, as above.
    let name = unsafe { std::ffi::CStr::from_ptr(name) };
    name.to_str().ok().map(str::to_owned)
}

/// An empty graph that knows AudioMosh's own pid and binary, for [`watch`] to fill.
pub(crate) fn fresh_graph() -> Rc<RefCell<Graph>> {
    Rc::new(RefCell::new(own_graph()))
}

fn own_graph() -> Graph {
    Graph {
        own_pid: std::process::id(),
        own_binary: own_binary(),
        ..Graph::default()
    }
}

fn snapshot() -> Result<Graph, CaptureError> {
    snapshot_within(None)
}

/// `None` waits for the server as long as it takes.
fn snapshot_within(limit: Option<std::time::Duration>) -> Result<Graph, CaptureError> {
    read_once(own_graph, limit)
}

/// What the server lists now, in the mirror `empty` makes.
fn read_once<S: Mirror + Default + 'static>(
    empty: fn() -> S,
    limit: Option<std::time::Duration>,
) -> Result<S, CaptureError> {
    // libpipewire starts with the connection, and names this process only then.
    let conn = Conn::new()?;
    let mirror = Rc::new(RefCell::new(empty()));
    let _watch = watch(&conn.core, &mirror)?;
    // The first roundtrip lists the globals, the second brings the info of those it bound.
    conn.sync(limit)?;
    conn.sync(limit)?;
    Ok(mirror.take())
}

/// Whether this process plays to a Bluetooth output now, from the output its stream is linked to,
/// wherever the session manager put it. Waits `limit` at most for each of two answers.
pub(crate) fn own_output_wireless(
    limit: std::time::Duration,
) -> Result<Option<bool>, CaptureError> {
    let seen = read_once(|| WithOutputs(own_graph()), Some(limit))?;
    Ok(seen.0.own_wireless())
}

/// The apps, as `list_apps` gives them, from a server that answers within `limit`.
pub(crate) fn apps_within(limit: std::time::Duration) -> Result<Vec<AppInfo>, CaptureError> {
    Ok(snapshot_within(Some(limit))?.apps())
}

pub fn list_apps() -> Result<Vec<AppInfo>, CaptureError> {
    Ok(snapshot()?.apps())
}

pub fn discord_share_active() -> Result<bool, CaptureError> {
    Ok(!snapshot()?.discord_capture.is_empty())
}

pub fn list_input_devices() -> Result<Vec<String>, CaptureError> {
    let mut names: Vec<_> = snapshot()?.sources.into_values().collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// Interleaved 48 kHz `f32` with these channel positions.
fn format_pod(positions: &[u32]) -> Vec<u8> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32LE);
    info.set_rate(48_000);
    info.set_channels(positions.len() as u32);
    let mut position = [0; pw::spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    position[..positions.len()].copy_from_slice(positions);
    info.set_position(position);
    let obj = Object {
        type_: pw::spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: pw::spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(obj))
        .expect("serializing into a Vec cannot fail")
        .0
        .into_inner()
}

struct Ring {
    producer: Producer<f32>,
    dropped: Arc<AtomicU64>,
    /// The slot gains of an app capture, which delivers [`CHANNELS`] channels. `None` for a
    /// device, which delivers stereo.
    gains: Option<Arc<Gains>>,
}

/// Real-time callback: no locks, no allocation. An app capture's slots are scaled by their gains
/// and mixed to stereo. When the ring is full the newest samples are dropped, always in whole
/// stereo frames.
fn on_process(stream: &pw::stream::Stream, ring: &mut Ring) {
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let Some(data) = buffer.datas_mut().first_mut() else {
        return;
    };
    let (offset, size) = (data.chunk().offset() as usize, data.chunk().size() as usize);
    let Some(bytes) = data.data() else { return };
    let end = (offset + size).min(bytes.len());
    let bytes = &bytes[offset.min(end)..end];
    let samples = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b));
    let (total, n) = match &ring.gains {
        None => {
            let total = (bytes.len() / 4) & !1;
            let n = ring.producer.slots().min(total) & !1;
            if let Ok(chunk) = ring.producer.write_chunk_uninit(n) {
                chunk.fill_from_iter(samples);
            }
            (total, n)
        }
        Some(gains) => {
            let gains = gains.load();
            let frames = bytes.as_chunks::<{ 4 * CHANNELS }>().0;
            let total = frames.len() * 2;
            let n = ring.producer.slots().min(total) & !1;
            if let Ok(chunk) = ring.producer.write_chunk_uninit(n) {
                chunk.fill_from_iter(frames.iter().flat_map(|f| {
                    let f = f.as_chunks::<4>().0;
                    let frame: [f32; CHANNELS] = std::array::from_fn(|i| f32::from_le_bytes(f[i]));
                    gain::mix_frame(&frame, &gains)
                }));
            }
            (total, n)
        }
    };
    if total > n {
        ring.dropped
            .fetch_add((total - n) as u64, Ordering::Relaxed);
    }
}

enum Command {
    Quit,
    /// Request number `id`: silence the apps, or restore them.
    Silence {
        id: u64,
        on: bool,
    },
}

fn run(
    target: CaptureTarget,
    producer: Producer<f32>,
    dropped: Arc<AtomicU64>,
    answers: Arc<Mutex<Answers>>,
    commands: pw::channel::Receiver<Command>,
    ready: &mpsc::Sender<Result<(), CaptureError>>,
) -> Result<(), CaptureError> {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let own_pid = std::process::id();
    let own_name = format!(
        "audiomosh-capture-{own_pid}-{}",
        SEQ.fetch_add(1, Ordering::Relaxed)
    );

    let conn = Conn::new()?;
    let core = &conn.core;
    let mut props = properties! {
        "media.type" => "Audio",
        "media.category" => "Capture",
        "media.role" => "Music",
        "node.name" => own_name.as_str(),
    };
    let device = match &target {
        CaptureTarget::Device(d) => {
            if let Some(name) = d {
                props.insert("target.object", name.as_str());
            }
            true
        }
        _ => false,
    };
    let gains = Arc::new(Gains::new(0.0));
    let stream = pw::stream::StreamBox::new(core, "audiomosh-capture", props)?;
    let _listener = stream
        .add_local_listener_with_user_data(Ring {
            producer,
            dropped,
            gains: (!device).then(|| gains.clone()),
        })
        .process(on_process)
        .register()?;
    // Its own listener, so the real-time callback's data is never shared with this one.
    let _state = stream
        .add_local_listener::<()>()
        .state_changed({
            let mainloop = conn.mainloop.clone();
            move |_, _, _, new| {
                // A failed or unconnected stream has lost its node: no buffer will come again.
                if matches!(new, StreamState::Error(_) | StreamState::Unconnected) {
                    mainloop.quit();
                }
            }
        })
        .register()?;
    let positions: Vec<u32> = if device {
        vec![
            pw::spa::sys::SPA_AUDIO_CHANNEL_FL,
            pw::spa::sys::SPA_AUDIO_CHANNEL_FR,
        ]
    } else {
        (0..CHANNELS as u32)
            .map(|i| pw::spa::sys::SPA_AUDIO_CHANNEL_AUX0 + i)
            .collect()
    };
    let pod = format_pod(&positions);
    let mut params = [Pod::from_bytes(&pod).expect("format_pod builds a valid pod")];
    let mut flags = pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS;
    if device {
        flags |= pw::stream::StreamFlags::AUTOCONNECT;
    }
    stream.connect(pw::spa::utils::Direction::Input, None, flags, &mut params)?;

    let graph = Graph {
        own_name,
        own_pid,
        own_binary: own_binary(),
        ..Graph::default()
    };
    let state = Rc::new(RefCell::new(State {
        graph,
        slots: Slots::default(),
        gains,
        links: HashMap::new(),
        park: None,
        leaving: vec![],
        request: None,
        ended: false,
        answers,
        core: core.clone(),
        target,
    }));
    let _commands = commands.attach(conn.mainloop.loop_(), {
        let (mainloop, state) = (conn.mainloop.clone(), state.clone());
        move |command| match command {
            Command::Quit => mainloop.quit(),
            Command::Silence { id, on } => state.borrow_mut().ask(id, on),
        }
    });
    let _done = core
        .add_listener_local()
        .done({
            let state = state.clone();
            move |_, seq| state.borrow_mut().done(seq)
        })
        .register();
    let ending = Rc::new(Cell::new(false));
    let timer = conn.mainloop.loop_().add_timer({
        let (mainloop, state, ending) = (conn.mainloop.clone(), state.clone(), ending.clone());
        move |_| {
            let mut s = state.borrow_mut();
            s.tick();
            if ending.get() && s.leaving.is_empty() {
                mainloop.quit();
            }
        }
    });
    let _ = timer.update_timer(Some(TICK), Some(TICK));
    let registry = if device {
        None
    } else {
        Some(watch(core, &state)?)
    };

    let _ = ready.send(Ok(()));
    // Runs until `Handle::drop`, until the server goes away, or until the stream loses its node.
    conn.mainloop.run();

    // The registry still says when the streams have left the park sink.
    state.borrow_mut().end();
    ending.set(true);
    while !state.borrow().leaving.is_empty() && !conn.dead.get() {
        conn.mainloop.run();
    }
    // Stop following the registry first, or the removal of each link below re-syncs and makes
    // it again. Links must be gone on the server before `Capture::drop` returns.
    drop(registry);
    let mut state = state.borrow_mut();
    state.clear();
    drop(state);
    conn.roundtrip()
}

pub struct Handle {
    commands: pw::channel::Sender<Command>,
    answers: Arc<Mutex<Answers>>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    /// False once the capture thread has ended, as it does when the server goes away or the
    /// capture stream loses its node.
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    pub fn silence(&self) -> Silence {
        // Read first: a loop that ends after this is one that still ran.
        let running = self.is_running();
        let a = self.answers.lock().unwrap();
        match &a.now {
            Silence::Off(why) if a.asked == a.answered => Silence::Off(why.clone()),
            // The loop restored everything when it ended. If it panicked, the sink went with its
            // connection.
            _ if !running => Silence::Off(Some(STOPPED.into())),
            _ if a.asked != a.answered => Silence::Pending,
            now => now.clone(),
        }
    }

    pub fn discord_share(&self) -> bool {
        self.answers.lock().unwrap().discord_share
    }

    /// Never waits: the loop does the work, and [`silence`](Self::silence) tells.
    pub fn set_silenced(&self, on: bool) {
        let mut a = self.answers.lock().unwrap();
        a.asked += 1;
        let _ = self.commands.send(Command::Silence { id: a.asked, on });
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn open(
    target: CaptureTarget,
    producer: Producer<f32>,
    dropped: Arc<AtomicU64>,
) -> Result<Handle, CaptureError> {
    if let CaptureTarget::Device(Some(name)) = &target
        && !list_input_devices()?.contains(name)
    {
        return Err(CaptureError::DeviceNotFound(name.clone()));
    }
    let (commands, commands_rx) = pw::channel::channel();
    let answers = Arc::new(Mutex::new(Answers {
        asked: 0,
        answered: 0,
        now: Silence::Off(None),
        discord_share: false,
    }));
    let (ready_tx, ready_rx) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("mosh-capture".into())
        .spawn({
            let answers = answers.clone();
            move || {
                if let Err(e) = run(target, producer, dropped, answers, commands_rx, &ready_tx) {
                    let _ = ready_tx.send(Err(e));
                }
            }
        })
        .map_err(|e| CaptureError::Backend(e.to_string()))?;
    let handle = Handle {
        commands,
        answers,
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

    fn graph(ports: &[(u32, u32, bool, Chan)]) -> Graph {
        let ports = ports
            .iter()
            .map(|&(id, node, out, chan)| (id, Port { node, out, chan }))
            .collect();
        Graph {
            ports,
            ..Graph::default()
        }
    }

    #[test]
    fn silencing_is_refused_for_a_discord_share_or_a_fixed_stream() {
        let (client, stream) = (ObjectType::Client, ObjectType::Node);
        let mut g = Graph::default();
        assert!(g.add(1, &client, properties! { "x" => "x" }.dict()));
        g.client_info(1, properties! { "pipewire.sec.pid" => "7" }.dict());
        let movable = properties! { "client.id" => "1", "node.autoconnect" => "true" };
        g.node_info(2, movable.dict());
        // Nothing but the session manager, which a unit test has not, stands in the way.
        let why = |g: &Graph| g.blocked(&g.apps()).unwrap();
        assert!(why(&g).to_string().contains("session manager"));
        let mut fixed = movable.clone();
        fixed.insert("node.dont-reconnect", "true");
        g.node_info(3, fixed.dict());
        assert!(why(&g).to_string().contains("cannot be moved"));
        g.add(
            4,
            &stream,
            properties! { "node.name" => "discord_capture" }.dict(),
        );
        assert!(why(&g).to_string().contains("Discord"));
        g.remove(4);
        g.remove(3);
        assert!(why(&g).to_string().contains("session manager"));
    }

    #[test]
    fn a_loop_that_panicked_silences_nothing() {
        // With a request answered, and with one it never answered.
        for asked in [1, 2] {
            let handle = Handle {
                commands: pw::channel::channel().0,
                answers: Arc::new(Mutex::new(Answers {
                    asked,
                    answered: 1,
                    now: Silence::On(vec![]),
                    discord_share: false,
                })),
                thread: Some(std::thread::spawn(|| panic!("on purpose"))),
            };
            while handle.is_running() {
                std::thread::yield_now();
            }
            assert!(matches!(handle.silence(), Silence::Off(Some(_))));
        }
    }

    #[test]
    fn only_a_dropped_connection_is_lost() {
        for e in [libc::EPIPE, libc::ECONNRESET, libc::EPROTO, libc::ENOMEM] {
            assert!(connection_lost(pw::core::PW_ID_CORE, -e), "{e}");
            assert!(!connection_lost(5, -e), "{e} on another object");
        }
        assert!(!connection_lost(pw::core::PW_ID_CORE, -libc::ENOENT));
    }

    fn slots(nodes: &[u32]) -> Slots {
        let mut s = Slots::default();
        s.assign(nodes);
        s
    }

    #[test]
    fn links_match_channels_and_mono_feeds_both() {
        // own node 9 has inputs 90 to 93 (AUX0 to AUX3); app 1 is stereo, app 2 is mono, app 3
        // unselected.
        let g = graph(&[
            (90, 9, false, Chan::Aux(0)),
            (91, 9, false, Chan::Aux(1)),
            (92, 9, false, Chan::Aux(2)),
            (93, 9, false, Chan::Aux(3)),
            (10, 1, true, Chan::Fl),
            (11, 1, true, Chan::Fr),
            (20, 2, true, Chan::Mono),
            (30, 3, true, Chan::Fl),
            (12, 1, true, Chan::Other),
        ]);
        let want = wanted_links(&g, &slots(&[1, 2]), 9);
        assert_eq!(
            want,
            BTreeSet::from([(10, 90), (11, 91), (20, 92), (20, 93)])
        );
    }

    #[test]
    fn several_apps_never_share_an_input_port() {
        let mut ports = vec![];
        for ch in 0..CHANNELS as u32 {
            ports.push((100 + ch, 9, false, Chan::Aux(ch)));
        }
        for app in 1..=4 {
            ports.push((10 * app, app, true, Chan::Fl));
            ports.push((10 * app + 1, app, true, Chan::Fr));
        }
        let g = graph(&ports);
        let want = wanted_links(&g, &slots(&[1, 2, 3, 4]), 9);
        let inputs: BTreeSet<u32> = want.iter().map(|&(_, i)| i).collect();
        assert_eq!((want.len(), inputs.len()), (8, 8));
    }

    #[test]
    fn an_app_keeps_its_slot_and_a_freed_slot_waits_its_turn() {
        let mut s = slots(&[5, 6, 7]);
        assert_eq!(s.of, BTreeMap::from([(5, 0), (6, 1), (7, 2)]));
        s.assign(&[5, 7]);
        s.assign(&[5, 7, 8]);
        assert_eq!(s.of[&5], 0);
        assert_eq!(s.of[&7], 2);
        assert_eq!(s.of[&8], 3, "slot 1 was freed just now, so it goes last");
        s.assign(&[]);
        assert!(s.of.is_empty());
        assert_eq!(s.free.len(), SHARED);
    }

    #[test]
    fn a_slot_freed_in_this_sync_is_not_handed_out_in_it() {
        let mut s = slots(&(1..=15).collect::<Vec<_>>());
        assert!(s.free.is_empty());
        // Node 1 leaves as node 99 arrives: 99 shares, and 1's slot is free from the next sync.
        s.assign(&(2..=15).chain([99]).collect::<Vec<_>>());
        assert_eq!(s.of[&99], SHARED);
        assert_eq!(s.free, [0]);
        // Then 99 moves into it, and a newer node shares.
        s.assign(&(2..=15).chain([99, 100]).collect::<Vec<_>>());
        assert_eq!((s.of[&99], s.of[&100]), (0, SHARED));
        assert!(s.free.is_empty());
    }

    #[test]
    fn apps_past_the_free_slots_share_the_last_one() {
        let nodes: Vec<u32> = (1..=20).collect();
        let s = slots(&nodes);
        let shared: Vec<u32> =
            s.of.iter()
                .filter(|&(_, &slot)| slot == SHARED)
                .map(|(&n, _)| n)
                .collect();
        assert_eq!(shared, (16..=20).collect::<Vec<_>>());
        let mut s = s;
        s.assign(&nodes[1..]);
        assert_eq!(
            s.free,
            [0],
            "node 1's slot is free, the shared slot never is"
        );
    }

    fn volume(volume: f32, mute: bool, channels: &[f32], map: &[u32]) -> Volume {
        Volume {
            volume,
            mute,
            channels: channels.to_vec(),
            map: map.to_vec(),
            min: 0.0,
            max: MAX_VOLUME,
        }
    }

    const FL: u32 = pw::spa::sys::SPA_AUDIO_CHANNEL_FL;
    const FR: u32 = pw::spa::sys::SPA_AUDIO_CHANNEL_FR;
    const MONO: u32 = pw::spa::sys::SPA_AUDIO_CHANNEL_MONO;

    #[test]
    fn the_undo_is_the_inverse_of_volume_times_each_channel() {
        let (l, r) = volume(0.5, false, &[0.25, 0.1], &[FL, FR]).undo();
        assert!((l - 8.0).abs() < 1e-4 && (r - 20.0).abs() < 1e-3, "{l} {r}");
        // The map decides which volume is left: here FR comes first.
        let (l, r) = volume(1.0, false, &[0.1, 0.25], &[FR, FL]).undo();
        assert!((l - 4.0).abs() < 1e-5 && (r - 10.0).abs() < 1e-4, "{l} {r}");
        // Without a map, by position. One volume for both. None at all is unity.
        assert_eq!(volume(1.0, false, &[0.5, 0.25], &[]).undo(), (2.0, 4.0));
        assert_eq!(volume(1.0, false, &[0.5], &[]).undo(), (2.0, 2.0));
        assert_eq!(volume(1.0, false, &[], &[]).undo(), (1.0, 1.0));
        // A mono stream's one channel feeds both sides.
        assert_eq!(volume(1.0, false, &[0.5], &[MONO]).undo(), (2.0, 2.0));
        // A boost above 1 is undone too, so friends get the app's own level.
        assert_eq!(
            volume(2.0, false, &[1.0, 1.0], &[FL, FR]).undo(),
            (0.5, 0.5)
        );
    }

    #[test]
    fn a_muted_stream_and_one_under_the_floor_stay_silent() {
        assert_eq!(volume(1.0, true, &[1.0, 1.0], &[FL, FR]).undo(), (0.0, 0.0));
        assert_eq!(
            volume(1.0, false, &[0.0005, 1.0], &[FL, FR]).undo(),
            (0.0, 1.0)
        );
        assert_eq!(volume(0.0, false, &[1.0], &[]).undo(), (0.0, 0.0));
        assert_eq!(volume(f32::NAN, false, &[1.0], &[]).undo(), (0.0, 0.0));
        assert_eq!(volume(1.0, false, &[-1.0], &[]).undo(), (0.0, 0.0));
    }

    #[test]
    fn factors_are_clamped_to_the_stream_s_own_range() {
        // PipeWire applies at most `max`, so the undo must not undo more.
        let v = Volume {
            max: 2.0,
            ..volume(4.0, false, &[1.0], &[])
        };
        assert_eq!(v.undo(), (0.5, 0.5));
        let v = Volume {
            min: 0.5,
            ..volume(0.25, false, &[1.0], &[])
        };
        assert_eq!(v.undo(), (2.0, 2.0));
    }

    #[test]
    fn gains_follow_the_slots() {
        let s = slots(&[5, 6, 7]);
        let volumes = HashMap::from([
            (5, volume(1.0, false, &[0.25, 0.25], &[FL, FR])),
            (6, volume(1.0, true, &[1.0, 1.0], &[FL, FR])),
        ]);
        let g = slot_gains(&s, &volumes);
        assert_eq!(
            g[..6],
            [4.0, 4.0, 0.0, 0.0, 1.0, 1.0],
            "7's Props are unknown"
        );
        assert!(g[6..].iter().all(|&x| x == 0.0), "unused slots are silent");
        // An app in the shared slot passes at 1, whatever its volume.
        let mut s = slots(&(1..=15).collect::<Vec<_>>());
        s.assign(&(1..=16).collect::<Vec<_>>());
        let volumes = HashMap::from([(16, volume(1.0, false, &[0.25], &[]))]);
        let g = slot_gains(&s, &volumes);
        assert_eq!(g[2 * SHARED..], [1.0, 1.0]);
    }

    fn props_pod(props: Vec<(u32, Value)>) -> Vec<u8> {
        let obj = Object {
            type_: pw::spa::utils::SpaTypes::ObjectParamProps.as_raw(),
            id: ParamType::Props.as_raw(),
            properties: props
                .into_iter()
                .map(|(key, value)| pw::spa::pod::Property {
                    key,
                    flags: pw::spa::pod::PropertyFlags::empty(),
                    value,
                })
                .collect(),
        };
        PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(obj))
            .unwrap()
            .0
            .into_inner()
    }

    #[test]
    fn props_parse_into_a_volume() {
        use pw::spa::pod::ValueArray;
        use pw::spa::sys::{
            SPA_PROP_channelMap, SPA_PROP_channelVolumes, SPA_PROP_mute, SPA_PROP_params,
            SPA_PROP_softVolumes, SPA_PROP_volume,
        };
        use pw::spa::utils::Id;
        let bytes = props_pod(vec![
            (SPA_PROP_volume, Value::Float(0.5)),
            (SPA_PROP_mute, Value::Bool(true)),
            (
                SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Float(vec![0.25, 0.125])),
            ),
            (
                SPA_PROP_channelMap,
                Value::ValueArray(ValueArray::Id(vec![Id(FL), Id(FR)])),
            ),
            (
                SPA_PROP_softVolumes,
                Value::ValueArray(ValueArray::Float(vec![1.0, 1.0])),
            ),
            (
                SPA_PROP_params,
                Value::Struct(vec![
                    Value::String("channelmix.min-volume".into()),
                    Value::Float(0.0),
                    Value::String("resample.quality".into()),
                    Value::Int(4),
                    Value::String("channelmix.max-volume".into()),
                    Value::Float(2.0),
                ]),
            ),
        ]);
        let mut g = Graph::default();
        assert!(g.props(7, Pod::from_bytes(&bytes).unwrap()));
        assert_eq!(
            g.volumes[&7],
            Volume {
                max: 2.0,
                ..volume(0.5, true, &[0.25, 0.125], &[FL, FR])
            }
        );
        assert!(!g.props(7, Pod::from_bytes(&bytes).unwrap()), "no change");
        // A Props without any volume leaves what is known, and a removed node forgets it.
        let other = props_pod(vec![(SPA_PROP_softVolumes, Value::Float(1.0))]);
        assert!(!g.props(7, Pod::from_bytes(&other).unwrap()));
        assert!(g.volumes.contains_key(&7));
        g.remove(7);
        assert!(g.volumes.is_empty());
    }

    #[test]
    fn props_of_unexpected_shapes_are_skipped_not_decoded() {
        use pw::spa::pod::ValueArray;
        use pw::spa::sys::{SPA_PROP_channelVolumes, SPA_PROP_volume};
        // Channel volumes as integers, a pointer, and a volume of the wrong type.
        let bytes = props_pod(vec![
            (
                SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Int(vec![1, 2])),
            ),
            (77, Value::Pointer(0, std::ptr::null())),
            (SPA_PROP_volume, Value::Int(1)),
        ]);
        assert_eq!(Volume::parse(Pod::from_bytes(&bytes).unwrap()), None);
        // A bitmap pod (type 12), which the generic decoder refuses, beside a good volume.
        let mut bytes = props_pod(vec![(SPA_PROP_volume, Value::Float(0.5))]);
        let prop: Vec<u8> = [78u32, 0, 4, pw::spa::sys::SPA_TYPE_Bitmap, 0xff, 0]
            .iter()
            .flat_map(|w| w.to_ne_bytes())
            .collect();
        bytes.extend(&prop);
        let size = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) + prop.len() as u32;
        bytes[..4].copy_from_slice(&size.to_ne_bytes());
        let v = Volume::parse(Pod::from_bytes(&bytes).unwrap()).unwrap();
        assert_eq!(v.volume, 0.5);
    }

    #[test]
    fn aux_ports_are_parsed_by_number() {
        let mut g = Graph::default();
        for (id, chan) in [(1, "AUX0"), (2, "AUX31"), (3, "AUXx"), (4, "FC")] {
            let p = props(&[
                ("node.id", "9"),
                ("port.direction", "in"),
                ("audio.channel", chan),
            ]);
            g.add(id, &ObjectType::Port, p.dict());
        }
        let chan = |id| g.ports[&id].chan;
        assert_eq!(
            [chan(1), chan(2), chan(3), chan(4)],
            [Chan::Aux(0), Chan::Aux(31), Chan::Other, Chan::Other]
        );
    }

    fn props(kv: &[(&str, &str)]) -> pw::properties::PropertiesBox {
        let mut p = pw::properties::PropertiesBox::new();
        for &(k, v) in kv {
            p.insert(k, v);
        }
        p
    }

    // Props below are trimmed from `pw-dump` on a PipeWire 1.6 desktop.
    fn discord_voice(g: &mut Graph) {
        let node = props(&[
            ("client.id", "166"),
            ("client.api", "pipewire-pulse"),
            ("application.name", "WEBRTC VoiceEngine"),
            ("node.name", "WEBRTC VoiceEngine"),
            ("media.class", "Stream/Output/Audio"),
        ]);
        let client = props(&[
            ("pipewire.sec.pid", "3710"),
            ("application.name", "WEBRTC VoiceEngine"),
        ]);
        let client_info = props(&[
            ("application.name", "WEBRTC VoiceEngine"),
            ("application.process.binary", "Discord"),
            ("application.process.id", "194622"),
            ("client.api", "pipewire-pulse"),
            ("pipewire.sec.pid", "3710"),
        ]);
        assert!(g.add(166, &ObjectType::Client, client.dict()));
        assert!(g.add(146, &ObjectType::Node, node.dict()));
        g.node_info(146, node.dict());
        g.client_info(166, client_info.dict());
    }

    #[test]
    fn the_output_that_my_stream_feeds_says_whether_it_is_bluetooth() {
        let mut g = Graph {
            own_pid: 7,
            ..Graph::default()
        };
        game(&mut g);
        g.client_info(50, props(&[("pipewire.sec.pid", "7")]).dict());
        g.node_info(51, props(&[("client.id", "50")]).dict());
        // Outputs 60 to 62: a sound card, a headset, and an equalizer's virtual one.
        g.sink_info(60, props(&[("device.api", "alsa")]).dict());
        g.sink_info(61, props(&[("api.bluez5.codec", "sbc")]).dict());
        g.sink_info(62, props(&[("node.virtual", "true")]).dict());
        let link = |g: &mut Graph, from: &str, to: &str| {
            let p = props(&[("link.output.node", from), ("link.input.node", to)]);
            g.add(70, &ObjectType::Link, p.dict());
        };
        assert_eq!(g.own_wireless(), None, "not linked yet");
        link(&mut g, "202", "61");
        assert_eq!(g.own_wireless(), None, "the game's headset is not mine");
        for (output, want) in [("60", Some(false)), ("61", Some(true)), ("62", None)] {
            link(&mut g, "51", output);
            assert_eq!(g.own_wireless(), want, "output {output}");
        }
    }

    /// A native client, here a Proton game, that reports a pid other than its socket's.
    fn game(g: &mut Graph) {
        let node = props(&[
            ("client.id", "200"),
            ("application.name", "Halo Infinite"),
            ("node.name", "Halo Infinite"),
            ("media.class", "Stream/Output/Audio"),
        ]);
        let client_info = props(&[
            ("application.name", "Halo Infinite"),
            ("application.process.binary", "wine64-preloader"),
            ("application.process.id", "1"),
            ("pipewire.sec.pid", "552158"),
        ]);
        g.add(202, &ObjectType::Node, node.dict());
        g.node_info(202, node.dict());
        g.client_info(200, client_info.dict());
    }

    fn app(g: &Graph, node: u32) -> AppInfo {
        g.apps().into_iter().find(|a| a.node == node).unwrap()
    }

    #[test]
    fn pulse_stream_takes_pid_and_binary_from_its_client() {
        let mut g = Graph::default();
        discord_voice(&mut g);
        let a = app(&g, 146);
        assert_eq!(
            (a.pid, a.binary.as_deref()),
            (Some(194622), Some("Discord"))
        );
    }

    #[test]
    fn native_stream_takes_its_client_socket_pid() {
        let mut g = Graph::default();
        game(&mut g);
        let a = app(&g, 202);
        assert_eq!(
            (a.pid, a.binary.as_deref()),
            (Some(552158), Some("wine64-preloader"))
        );
    }

    /// AudioMosh in a pid namespace: the server reads its host pid, it knows its namespace pid.
    #[test]
    fn own_client_is_known_by_either_pid() {
        let mut g = Graph {
            own_pid: 3,
            own_binary: Some("mosh".into()),
            ..Graph::default()
        };
        game(&mut g);
        let node = props(&[
            ("client.id", "300"),
            ("node.name", "AudioMosh"),
            ("media.class", "Stream/Output/Audio"),
        ]);
        g.add(301, &ObjectType::Node, node.dict());
        g.node_info(301, node.dict());
        let client = props(&[
            ("pipewire.sec.pid", "9000"),
            ("application.process.id", "3"),
            ("application.process.binary", "mosh"),
        ]);
        g.client_info(300, client.dict());
        let nodes: Vec<_> = g.apps().iter().map(|a| a.node).collect();
        assert_eq!(nodes, [202]);
    }

    /// A native app under Proton can report a small namespace pid that equals AudioMosh's own.
    /// Only the socket pid, or the reported pid together with AudioMosh's binary, marks a client
    /// as own.
    #[test]
    fn a_foreign_client_that_reports_our_pid_is_still_an_app() {
        let mut g = Graph {
            own_pid: 3,
            own_binary: Some("mosh".into()),
            ..Graph::default()
        };
        let node = props(&[
            ("client.id", "300"),
            ("node.name", "Some Game"),
            ("media.class", "Stream/Output/Audio"),
        ]);
        g.add(301, &ObjectType::Node, node.dict());
        g.node_info(301, node.dict());
        let client = props(&[
            ("pipewire.sec.pid", "9000"),
            ("application.process.id", "3"),
            ("application.process.binary", "wine64-preloader"),
        ]);
        g.client_info(300, client.dict());
        let nodes: Vec<_> = g.apps().iter().map(|a| a.node).collect();
        assert_eq!(nodes, [301]);
    }

    /// One stream from client 300 and its client info, then the listed app nodes.
    fn apps_with_client(own_binary: Option<&str>, client: &[(&str, &str)]) -> Vec<u32> {
        let mut g = Graph {
            own_pid: 3,
            own_binary: own_binary.map(str::to_owned),
            ..Graph::default()
        };
        let node = props(&[
            ("client.id", "300"),
            ("node.name", "Some Stream"),
            ("media.class", "Stream/Output/Audio"),
        ]);
        g.add(301, &ObjectType::Node, node.dict());
        g.node_info(301, node.dict());
        g.client_info(300, props(client).dict());
        g.apps().iter().map(|a| a.node).collect()
    }

    #[test]
    fn own_client_is_known_by_its_socket_pid_alone() {
        let client = [
            ("pipewire.sec.pid", "3"),
            ("application.process.id", "77"),
            ("application.process.binary", "other"),
        ];
        assert_eq!(apps_with_client(Some("mosh"), &client), [] as [u32; 0]);
    }

    #[test]
    fn a_reported_pid_is_not_own_when_our_binary_is_unknown() {
        let client = [
            ("pipewire.sec.pid", "9000"),
            ("application.process.id", "3"),
            ("application.process.binary", "mosh"),
        ];
        assert_eq!(apps_with_client(None, &client), [301]);
    }

    #[test]
    fn stream_waits_for_its_client_info() {
        let mut g = Graph::default();
        let node = props(&[
            ("client.id", "200"),
            ("node.name", "Halo Infinite"),
            ("media.class", "Stream/Output/Audio"),
        ]);
        g.add(202, &ObjectType::Node, node.dict());
        g.node_info(202, node.dict());
        assert!(g.apps().is_empty());
    }

    /// The playback half of a module-loopback virtual sink, owned by the PipeWire daemon.
    fn loopback(g: &mut Graph) {
        let node = props(&[
            ("client.id", "37"),
            ("node.description", "Headphones (Out 3-4)"),
            ("node.name", "air_headphones.playback"),
            ("media.class", "Stream/Output/Audio"),
        ]);
        let node_info = props(&[
            ("client.id", "37"),
            ("node.name", "air_headphones.playback"),
            ("media.class", "Stream/Output/Audio"),
            ("node.virtual", "true"),
            ("node.passive", "true"),
            ("node.group", "loopback-2329-30"),
            ("node.link-group", "loopback-2329-30"),
            ("audio.position", "[ AUX2 AUX3 ]"),
        ]);
        let client_info = props(&[
            ("application.name", "pipewire"),
            ("application.process.binary", "pipewire"),
            ("application.process.id", "2329"),
            ("pipewire.sec.pid", "2329"),
            ("core.daemon", "true"),
        ]);
        assert!(g.add(40, &ObjectType::Node, node.dict()));
        g.node_info(40, node_info.dict());
        g.client_info(37, client_info.dict());
    }

    #[test]
    fn loopback_playback_is_not_an_app() {
        let mut g = Graph::default();
        loopback(&mut g);
        game(&mut g);
        let t = CaptureTarget::EverythingExcept(vec![]);
        assert_eq!(selected(&g.apps(), &t, 100), [202]);
    }

    #[test]
    fn stream_waits_for_its_node_info() {
        let mut g = Graph::default();
        let node = props(&[
            ("client.id", "37"),
            ("node.name", "air_headphones.playback"),
            ("media.class", "Stream/Output/Audio"),
        ]);
        g.add(40, &ObjectType::Node, node.dict());
        g.client_info(37, props(&[("pipewire.sec.pid", "2329")]).dict());
        assert!(g.apps().is_empty());
    }

    #[test]
    fn default_exclusions_skip_discord_voice() {
        let mut g = Graph::default();
        discord_voice(&mut g);
        game(&mut g);
        let t = CaptureTarget::EverythingExcept(super::super::default_exclusions());
        assert_eq!(selected(&g.apps(), &t, 100), [202]);
    }
}

/// Live tests need a running PipeWire and WirePlumber. They load a null sink and play into it,
/// so nothing reaches the speakers, and they touch no stream or link they did not create.
#[cfg(test)]
mod live {
    use super::super::{AppMatch, Capture, open};
    use super::*;
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    const SINK: &str = "mosh_test_p5b";
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// A file with 30 s of a stereo tone of amplitude 0.5.
    pub(super) fn tone_wav(name: &str, hz: f32) -> std::path::PathBuf {
        let wav = std::env::temp_dir().join(format!("{name}-{hz}.wav"));
        let mut bytes = Vec::new();
        let frames = 48_000u32 * 30;
        let data_len = frames * 4;
        bytes.extend(b"RIFF");
        bytes.extend((36 + data_len).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend([1, 0, 2, 0]); // PCM, stereo
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend((48_000u32 * 4).to_le_bytes());
        bytes.extend([4, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend(data_len.to_le_bytes());
        for i in 0..frames {
            let s =
                ((i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin() * 0.5 * 32767.0) as i16;
            bytes.extend(s.to_le_bytes());
            bytes.extend(s.to_le_bytes());
        }
        std::fs::write(&wav, bytes).unwrap();
        wav
    }

    /// Null sink and tone players, torn down on drop even when a test fails.
    struct Rig {
        module: String,
        players: Vec<Child>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    /// Panics when another app captures every new output stream. Discord's screen share with
    /// audio creates `discord_capture` nodes that link to each new stream, including test
    /// players on a null sink, so a test tone would reach the owner's Discord call.
    pub(crate) fn assert_no_foreign_capture() {
        assert!(
            !crate::capture::discord_share_active(),
            "refusing to play test audio: a Discord screen share with audio is capturing every \
             output stream (discord_capture nodes exist). Stop the share and rerun."
        );
    }

    impl Rig {
        fn new() -> Self {
            let lock = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            assert_no_foreign_capture();
            let out = Command::new("pactl")
                .args([
                    "load-module",
                    "module-null-sink",
                    &format!("sink_name={SINK}"),
                ])
                .output()
                .expect("pactl");
            assert!(
                out.status.success(),
                "null sink: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let module = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            Rig {
                module,
                players: vec![],
                _lock: lock,
            }
        }

        fn play(&mut self, app: &str, hz: f32) {
            let wav = tone_wav(app, hz);
            let child = Command::new("pw-play")
                .args([
                    "--target",
                    SINK,
                    "-P",
                    // A media.role of its own: WirePlumber saves a stream's volume under its role
                    // first, and pw-play's default, Music, is the owner's players' too.
                    &format!(
                        "{{ application.name = \"{app}\" media.role = \"{app}\" \
                         node.dont-reconnect = true node.dont-fallback = true }}"
                    ),
                ])
                .arg(&wav)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("pw-play");
            self.players.push(child);
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            for p in &mut self.players {
                let _ = p.kill();
                let _ = p.wait();
            }
            let _ = Command::new("pactl")
                .args(["unload-module", &self.module])
                .status();
        }
    }

    /// Amplitude of the `hz` component, by the Goertzel recurrence.
    pub(super) fn tone(samples: &[f32], hz: f32) -> f32 {
        let w = std::f32::consts::TAU * hz / 48_000.0;
        let c = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0f32, 0.0f32);
        for &x in samples {
            let s = x + c * s1 - s2;
            s2 = s1;
            s1 = s;
        }
        2.0 * (s1 * s1 + s2 * s2 - c * s1 * s2).max(0.0).sqrt() / samples.len() as f32
    }

    /// Left channel of two seconds of capture, after a short settle.
    fn record(cap: &mut Capture) -> Vec<f32> {
        let mut all = Vec::new();
        let end = Instant::now() + Duration::from_secs(10);
        while all.len() < 48_000 * 2 * 3 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
            cap.read(&mut all);
        }
        assert!(all.len() >= 48_000 * 2 * 3, "only {} samples", all.len());
        all.iter().skip(48_000 * 2).step_by(2).copied().collect()
    }

    fn wait_for_app(name: &str) {
        let end = Instant::now() + Duration::from_secs(5);
        while !list_apps().unwrap().iter().any(|a| a.name == name) {
            assert!(Instant::now() < end, "{name} never appeared");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    #[ignore]
    fn capture_app_by_name_holds_its_tone() {
        let mut rig = Rig::new();
        rig.play("mosh-test-a", 440.0);
        wait_for_app("mosh-test-a");
        let mut cap = open(CaptureTarget::Apps(vec![AppMatch::Name(
            "mosh-test-a".into(),
        )]))
        .unwrap();
        let left = record(&mut cap);
        let (peak_hz, peak) = (800..960)
            .map(|i| i as f32 / 2.0)
            .map(|hz| (hz, tone(&left, hz)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        println!("peak {peak_hz} Hz at {peak:.3}, dropped {}", cap.dropped());
        assert!((peak_hz - 440.0).abs() <= 2.0 && peak > 0.2);
    }

    #[test]
    #[ignore]
    fn capture_everything_except_skips_excluded_app() {
        let mut rig = Rig::new();
        rig.play("mosh-test-a", 440.0);
        rig.play("mosh-test-b", 660.0);
        wait_for_app("mosh-test-a");
        wait_for_app("mosh-test-b");
        let mut cap = open(CaptureTarget::EverythingExcept(vec![AppMatch::Name(
            "mosh-test-a".into(),
        )]))
        .unwrap();
        let left = record(&mut cap);
        let (a, b) = (tone(&left, 440.0), tone(&left, 660.0));
        println!(
            "440 Hz {a:.5}, 660 Hz {b:.5}, ratio {:.1} dB",
            20.0 * (b / a).log10()
        );
        assert!(b > 0.2 && a < b / 31.6);
    }

    fn linked_into(node_name: &str) -> bool {
        let out = Command::new("pw-link").arg("-l").output().expect("pw-link");
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines().peekable();
        while let Some(l) = lines.next() {
            if l.starts_with(node_name) && lines.peek().is_some_and(|n| n.contains("|<-")) {
                return true;
            }
        }
        false
    }

    #[test]
    #[ignore]
    fn capture_drop_removes_its_links() {
        let mut rig = Rig::new();
        rig.play("mosh-test-a", 440.0);
        wait_for_app("mosh-test-a");
        let prefix = format!("audiomosh-capture-{}", std::process::id());
        let cap = open(CaptureTarget::Apps(vec![AppMatch::Name(
            "mosh-test-a".into(),
        )]))
        .unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while !linked_into(&prefix) {
            assert!(Instant::now() < end, "no link appeared");
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(cap);
        let listing = Command::new("pw-link").arg("-l").output().unwrap().stdout;
        assert!(
            !String::from_utf8_lossy(&listing).contains(&prefix),
            "capture ports or links remain"
        );
    }

    /// Sets a stream's `Props` the way a desktop mixer does. Only ever on the rig's own players
    /// and sink: AudioMosh itself never writes an app's volume.
    /// pw-cli exits 0 on an unknown id or a malformed pod too, so an error shows only on stderr.
    fn set_props(node: u32, props: &str) {
        let out = Command::new("pw-cli")
            .args(["set-param", &node.to_string(), "Props", props])
            .stdout(Stdio::null())
            .output()
            .expect("pw-cli");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && err.trim().is_empty(),
            "pw-cli set-param {node} Props {props}: {err}"
        );
    }

    fn app_node(name: &str) -> u32 {
        list_apps()
            .unwrap()
            .into_iter()
            .find(|a| a.name == name)
            .unwrap_or_else(|| panic!("{name} is not listed"))
            .node
    }

    /// The amplitude of `hz` in fresh capture, once a volume change has settled.
    fn level(cap: &mut Capture, hz: f32) -> f32 {
        std::thread::sleep(Duration::from_millis(300));
        cap.read(&mut Vec::new());
        tone(&record(cap), hz)
    }

    fn report(what: &str, amp: f32, full: f32) {
        println!(
            "{what:<34} 440 Hz amplitude {amp:.5}  {:>7.1} dB",
            20.0 * (amp.max(1e-9) / full).log10()
        );
    }

    /// The measurement behind the volume undo, with a tone of amplitude 0.5: the app's own stream
    /// volume, then the null sink's volume, then a mute and a level under the floor. WirePlumber
    /// saves a stream's volume under its role, which `Rig::play` makes the app's name, and restores
    /// it on the next run, so the test resets it first and last.
    #[test]
    #[ignore]
    fn capture_level_ignores_stream_and_sink_volume() {
        const APP: &str = "mosh-test-volume";
        let mut rig = Rig::new();
        rig.play(APP, 440.0);
        wait_for_app(APP);
        let node = app_node(APP);
        set_props(
            node,
            "{ mute: false, volume: 1.0, channelVolumes: [ 1.0, 1.0 ] }",
        );
        let mut cap = open(CaptureTarget::Apps(vec![AppMatch::Name(APP.into())])).unwrap();
        let full = level(&mut cap, 440.0);
        report("stream 1.0, sink 1.0", full, 0.5);
        set_props(node, "{ channelVolumes: [ 0.25, 0.25 ] }");
        let quarter = level(&mut cap, 440.0);
        report("stream 0.25 (-12 dB), sink 1.0", quarter, 0.5);
        set_props(node, "{ channelVolumes: [ 1.0, 1.0 ] }");
        let sink = Command::new("pactl")
            .args(["set-sink-volume", SINK, "0.25"])
            .status()
            .expect("pactl");
        assert!(sink.success());
        let sink_quarter = level(&mut cap, 440.0);
        report("stream 1.0, sink 0.25 (-12 dB)", sink_quarter, 0.5);
        let _ = Command::new("pactl")
            .args(["set-sink-volume", SINK, "1.0"])
            .status();
        set_props(node, "{ mute: true }");
        let muted = level(&mut cap, 440.0);
        report("stream muted", muted, 0.5);
        set_props(node, "{ mute: false, channelVolumes: [ 0.0005, 0.0005 ] }");
        let floor = level(&mut cap, 440.0);
        report("stream 0.0005 (-66 dB)", floor, 0.5);
        set_props(
            node,
            "{ mute: false, volume: 1.0, channelVolumes: [ 1.0, 1.0 ] }",
        );
        assert!(full > 0.45, "full level {full}");
        assert!((quarter / full - 1.0).abs() < 0.01, "stream volume shows");
        assert!(
            (sink_quarter / full - 1.0).abs() < 0.01,
            "sink volume shows"
        );
        assert!(muted < 1e-4, "a muted stream is heard");
        assert!(floor < 1e-4, "a stream under the floor is heard");
    }

    /// Two apps at different stream volumes, captured together: each reaches the capture at its
    /// full level, which no single gain after PipeWire's mix could do.
    #[test]
    #[ignore]
    fn two_apps_at_different_volumes_both_reach_full_level() {
        const A: &str = "mosh-test-volume-a";
        const B: &str = "mosh-test-volume-b";
        let mut rig = Rig::new();
        rig.play(A, 440.0);
        rig.play(B, 660.0);
        wait_for_app(A);
        wait_for_app(B);
        let (a, b) = (app_node(A), app_node(B));
        set_props(
            a,
            "{ mute: false, volume: 1.0, channelVolumes: [ 0.25, 0.25 ] }",
        );
        set_props(
            b,
            "{ mute: false, volume: 0.5, channelVolumes: [ 0.1, 0.1 ] }",
        );
        let mut cap = open(CaptureTarget::Apps(vec![
            AppMatch::Name(A.into()),
            AppMatch::Name(B.into()),
        ]))
        .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        cap.read(&mut Vec::new());
        let left = record(&mut cap);
        let (la, lb) = (tone(&left, 440.0), tone(&left, 660.0));
        for (node, _) in [(a, A), (b, B)] {
            set_props(
                node,
                "{ mute: false, volume: 1.0, channelVolumes: [ 1.0, 1.0 ] }",
            );
        }
        report("app A at 0.25 (-12 dB)", la, 0.5);
        println!(
            "{:<34} 660 Hz amplitude {lb:.5}  {:>7.1} dB",
            "app B at 0.5 x 0.1 (-26 dB)",
            20.0 * (lb.max(1e-9) / 0.5).log10()
        );
        assert!((la / 0.5 - 1.0).abs() < 0.01, "app A at {la}");
        assert!((lb / 0.5 - 1.0).abs() < 0.01, "app B at {lb}");
    }

    /// Read-only: lists the session's app streams and creates nothing, so it is safe while
    /// another app captures every stream.
    #[test]
    #[ignore]
    fn session_apps_have_pids_and_no_virtual_streams() {
        let apps = super::super::list_apps().unwrap();
        let picked = selected(
            &apps,
            &CaptureTarget::EverythingExcept(super::super::default_exclusions()),
            std::process::id(),
        );
        for a in &apps {
            println!("{a:?} picked={}", picked.contains(&a.node));
        }
        for a in &apps {
            let pid = a.pid.unwrap_or_else(|| panic!("no pid: {a:?}"));
            assert!(
                std::path::Path::new(&format!("/proc/{pid}")).exists(),
                "pid of a dead process: {a:?}"
            );
            // Loopback, filter-chain, echo-cancel and combine-stream outputs re-emit a sink's mix.
            let info = Command::new("pw-cli")
                .args(["info", &a.node.to_string()])
                .output()
                .expect("pw-cli");
            assert!(
                !String::from_utf8_lossy(&info.stdout).contains("node.link-group"),
                "virtual stream listed: {a:?}"
            );
        }
    }
}

/// Tests against a private PipeWire daemon with no session manager and no devices, listening in
/// a temporary runtime dir. Each test reruns itself in a child process whose PipeWire env names
/// only that dir, so nothing it does can reach the session's graph or play a sound.
#[cfg(test)]
mod private {
    use super::super::{AppMatch, Capture, CaptureTarget, open};
    use std::io::Write;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    const DIR_VAR: &str = "MOSH_PRIVATE_PIPEWIRE";
    const CONF: &str = "
        context.properties = { core.daemon = true core.name = pipewire-0 support.dbus = false }
        context.spa-libs = {
            audio.convert.* = audioconvert/libspa-audioconvert
            support.* = support/libspa-support
        }
        context.modules = [
            { name = libpipewire-module-protocol-native }
            { name = libpipewire-module-access }
            { name = libpipewire-module-metadata }
            { name = libpipewire-module-client-node }
            { name = libpipewire-module-adapter }
            { name = libpipewire-module-link-factory }
        ]";

    /// The private daemon and its runtime dir. Kills the daemon on drop.
    struct Daemon {
        child: Child,
        dir: PathBuf,
    }

    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Arguments that make the test binary run `test` alone.
    fn only(test: &str) -> [String; 4] {
        [
            format!("capture::linux::private::{test}"),
            "--exact".into(),
            "--ignored".into(),
            "--nocapture".into(),
        ]
    }

    /// In the test process: reruns `test` in a child pointed at a fresh runtime dir, asserts it
    /// passed, and returns `None`. In that child: returns the dir.
    fn private_dir(test: &str) -> Option<PathBuf> {
        let Some(dir) = std::env::var_os(DIR_VAR).map(PathBuf::from) else {
            // Short: a socket's path holds 107 bytes.
            static DIRS: AtomicU32 = AtomicU32::new(0);
            let n = DIRS.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("mosh-pw-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args(only(test))
                .env(DIR_VAR, &dir)
                .env("XDG_RUNTIME_DIR", &dir)
                .env("PIPEWIRE_RUNTIME_DIR", &dir)
                .env("PIPEWIRE_REMOTE", "pipewire-0")
                .env("XDG_CONFIG_HOME", &dir)
                .env("XDG_STATE_HOME", &dir)
                .env("TMPDIR", &dir)
                .env(
                    "PULSE_SERVER",
                    format!("unix:{}/pulse/native", dir.display()),
                )
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={}/bus", dir.display()),
                )
                .env_remove("PIPEWIRE_CORE")
                .env_remove("PIPEWIRE_CONFIG_DIR")
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(
                status.success(),
                "{test} failed against its private PipeWire"
            );
            return None;
        };
        assert_eq!(
            std::env::var_os("PIPEWIRE_RUNTIME_DIR"),
            Some(dir.clone().into())
        );
        Some(dir)
    }

    /// Like `private_dir`, and in the child starts the daemon in the dir and returns it.
    fn private_daemon(test: &str) -> Option<Daemon> {
        Some(daemon(private_dir(test)?, CONF))
    }

    fn daemon(dir: PathBuf, config: &str) -> Daemon {
        let conf = dir.join("private.conf");
        std::fs::write(&conf, config).unwrap();
        let child = Command::new("pipewire")
            .arg("-c")
            .arg(&conf)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("pipewire");
        let daemon = Daemon { child, dir };
        until("the private daemon listens", || {
            UnixStream::connect(daemon.dir.join("pipewire-0")).is_ok()
        });
        daemon
    }

    mod park;

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Asserts that `cap` stops on its own within 5 s and that dropping it then returns. The wait
    /// and the drop run on another thread, so a capture that hangs fails the test, not stalls it.
    fn stops_on_its_own(cap: Capture) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(5);
            while cap.is_running() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = tx.send(cap.is_running());
            drop(cap);
            let _ = tx.send(false);
        });
        assert!(!rx.recv().unwrap(), "the capture still reports it runs");
        assert!(
            rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "dropping the stopped capture hangs"
        );
    }

    #[test]
    #[ignore]
    fn drop_returns_after_server_dies() {
        let Some(mut daemon) = private_daemon("drop_returns_after_server_dies") else {
            return;
        };
        let cap = open(CaptureTarget::Apps(vec![])).unwrap();
        assert!(cap.is_running());
        daemon.child.kill().unwrap();
        daemon.child.wait().unwrap();
        stops_on_its_own(cap);
    }

    /// The server destroys the capture's node, as `pw-cli destroy` or a session manager can.
    #[test]
    #[ignore]
    fn destroyed_node_stops_the_capture() {
        let Some(_daemon) = private_daemon("destroyed_node_stops_the_capture") else {
            return;
        };
        let cap = open(CaptureTarget::Apps(vec![])).unwrap();
        let own = format!("audiomosh-capture-{}-0", std::process::id());
        until("the capture node exists", || node_exists(&own));
        Command::new("pw-cli")
            .args(["destroy", &own])
            .output()
            .unwrap();
        until("the capture node is gone", || !node_exists(&own));
        stops_on_its_own(cap);
    }

    /// A server whose first message announces more fds than libpipewire takes. libpipewire then
    /// drops the connection with EPROTO, not EPIPE, and keeps the socket open.
    #[test]
    #[ignore]
    fn malformed_message_stops_the_capture() {
        let Some(dir) = private_dir("malformed_message_stops_the_capture") else {
            return;
        };
        let server = UnixListener::bind(dir.join("pipewire-0")).unwrap();
        std::thread::spawn(move || {
            let (mut sock, _) = server.accept().unwrap();
            // Header words: object id, opcode and size, seq, fd count. libpipewire takes 1024 fds.
            let header: Vec<u8> = [0u32, 0, 0, 2000]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect();
            sock.write_all(&header).unwrap();
            let _ = std::io::copy(&mut sock, &mut std::io::sink());
        });
        stops_on_its_own(open(CaptureTarget::Apps(vec![])).unwrap());
    }

    /// A null sink whose monitor ports put out FL and FR: an app that plays silence. The pw-cli
    /// child owns it and keeps it while its stdin is open.
    fn silent_app(name: &str) -> Child {
        let mut app = Command::new("pw-cli")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        writeln!(
            app.stdin.as_mut().unwrap(),
            "create-node adapter {{ factory.name=support.null-audio-sink node.name={name} \
             media.class=Stream/Output/Audio audio.position=[FL FR] \
             adapter.auto-port-config={{ mode=dsp monitor=true control=false position=preserve }} }}"
        )
        .unwrap();
        app
    }

    /// A node's ports, which a session manager would set up.
    const PORTS: &str = "{ mode=dsp monitor=true control=false position=preserve }";

    /// An app stream on a connection of this process, as AudioMosh's own playback makes one. It
    /// lives as long as the result.
    fn own_stream(name: &str) -> (pipewire::node::Node, super::Conn) {
        let conn = super::Conn::new().unwrap();
        let node = conn
            .core
            .create_object::<pipewire::node::Node>(
                "adapter",
                &pipewire::properties::properties! {
                    "factory.name" => "support.null-audio-sink",
                    "node.name" => name,
                    "media.class" => "Stream/Output/Audio",
                    "audio.position" => "[FL FR]",
                    "adapter.auto-port-config" => PORTS,
                },
            )
            .unwrap();
        conn.roundtrip().unwrap();
        (node, conn)
    }

    /// The output my stream plays to, as the server lists it, when the session manager moves it.
    #[test]
    #[ignore]
    fn a_headset_is_told_from_a_sound_card_and_a_virtual_output() {
        const TEST: &str = "a_headset_is_told_from_a_sound_card_and_a_virtual_output";
        let Some(_daemon) = private_daemon(TEST) else {
            return;
        };
        let _own = own_stream("mosh-own");
        let mut outputs = Command::new("pw-cli")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let cases = [
            ("card", "device.api=alsa", Some(false)),
            (
                "headset",
                "device.api=bluez5 device.bus=bluetooth",
                Some(true),
            ),
            ("equalizer", "node.virtual=true", None),
        ];
        for (name, bus, _) in cases {
            writeln!(
                outputs.stdin.as_mut().unwrap(),
                "create-node adapter {{ factory.name=support.null-audio-sink node.name={name} \
                 media.class=Audio/Sink audio.position=[FL FR] adapter.auto-port-config={PORTS} {bus} }}"
            )
            .unwrap();
        }
        let wireless = || super::own_output_wireless(Duration::from_secs(2)).unwrap();
        let link = |args: &[&str], name: &str| {
            let mut c = Command::new("pw-link");
            let to = format!("{name}:playback_FL");
            c.args(args).args(["mosh-own:monitor_FL", &to]);
            c.stderr(Stdio::null()).status().unwrap().success()
        };
        assert_eq!(wireless(), None, "not linked yet");
        for (name, _, want) in cases {
            until(&format!("my stream feeds {name}"), || link(&[], name));
            assert_eq!(wireless(), want, "{name}");
            assert!(link(&["-d"], name), "{name} unlinks");
        }
        let _ = outputs.kill();
        let _ = outputs.wait();
    }

    fn node_exists(name: &str) -> bool {
        let out = Command::new("pw-cli")
            .args(["ls", "Node"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&format!("node.name = \"{name}\""))
    }

    const IN_PID_NAMESPACE: &str = "MOSH_IN_PID_NAMESPACE";

    /// AudioMosh in a pid namespace (firejail, Flatpak, a container) against a daemon outside it.
    /// The server sees AudioMosh's host pid, while `std::process::id()` is its namespace pid.
    #[test]
    #[ignore]
    fn own_stream_in_a_pid_namespace_is_no_app() {
        const TEST: &str = "own_stream_in_a_pid_namespace_is_no_app";
        if std::env::var_os(IN_PID_NAMESPACE).is_none() {
            let Some(_daemon) = private_daemon(TEST) else {
                return;
            };
            let status = Command::new("unshare")
                .arg("-Urpf")
                .arg(std::env::current_exe().unwrap())
                .args(only(TEST))
                .env(IN_PID_NAMESPACE, "1")
                .status()
                .unwrap();
            assert!(status.success(), "{TEST} failed in its pid namespace");
            return;
        }
        let _own = own_stream("mosh-own");
        let mut other = silent_app("mosh-other");
        until("the other app exists", || node_exists("mosh-other"));
        assert!(node_exists("mosh-own"));
        let listed: Vec<_> = super::super::list_apps()
            .unwrap()
            .into_iter()
            .map(|a| a.name)
            .collect();
        let apps = super::list_apps().unwrap();
        let picked = super::super::selected(
            &apps,
            &CaptureTarget::EverythingExcept(vec![]),
            std::process::id(),
        );
        let picked: Vec<_> = apps
            .iter()
            .filter(|a| picked.contains(&a.node))
            .map(|a| a.name.as_str())
            .collect();
        let _ = other.kill();
        let _ = other.wait();
        assert_eq!(listed, ["mosh-other"], "apps listed");
        assert_eq!(picked, ["mosh-other"], "apps everything-except links");
    }

    fn link_count() -> usize {
        let out = Command::new("pw-cli")
            .args(["ls", "Link"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .matches("type PipeWire:Interface:Link")
            .count()
    }

    /// Links a silent app into the capture, drops the capture, and counts every link the server
    /// ever announced. Each link must be made once.
    // shortcut: catches a relink in about half the runs, upgrade if the shutdown order changes
    // again. With the watch dropped after the clear, as before 3201ff9, it failed in 17 of 32
    // runs: the capture asks for both links again every time, but the server makes them only
    // when it reads the request before the capture hangs up.
    #[test]
    #[ignore]
    fn drop_does_not_relink() {
        let Some(daemon) = private_daemon("drop_does_not_relink") else {
            return;
        };
        let log = daemon.dir.join("pw-mon.log");
        let mut mon = Command::new("pw-mon")
            .arg("-N")
            .stdout(std::fs::File::create(&log).unwrap())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut app = silent_app("mosh-silent");
        until("the app is listed", || {
            super::list_apps()
                .unwrap()
                .iter()
                .any(|a| a.name == "mosh-silent")
        });
        let cap = open(CaptureTarget::Apps(vec![AppMatch::Name(
            "mosh-silent".into(),
        )]))
        .unwrap();
        // Without a session manager no one gives the capture stream ports, so do it here.
        let own = format!("audiomosh-capture-{}-0", std::process::id());
        let position: Vec<String> = (0..super::CHANNELS)
            .map(|i| format!("\"AUX{i}\""))
            .collect();
        let config = format!(
            r#"{{ "direction": "Input", "mode": "dsp", "format": {{ "mediaType": "audio",
            "mediaSubtype": "raw", "format": "F32P", "rate": 48000, "channels": {},
            "position": [ {} ] }} }}"#,
            super::CHANNELS,
            position.join(", ")
        );
        until("the capture has ports", || {
            let _ = Command::new("pw-cli")
                .args(["set-param", &own, "PortConfig", &config])
                .output();
            let inputs = Command::new("pw-link").arg("-i").output().unwrap().stdout;
            String::from_utf8_lossy(&inputs).contains(&own)
        });
        until("both channels are linked", || link_count() == 2);
        drop(cap);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(link_count(), 0, "links outlive the capture");
        Command::new("kill")
            .args(["-INT", &mon.id().to_string()])
            .status()
            .unwrap();
        mon.wait().unwrap();
        let _ = app.kill();
        let _ = app.wait();
        let mut made = 0;
        let mut added = false;
        for line in std::fs::read_to_string(&log).unwrap().lines() {
            if !line.starts_with(char::is_whitespace) {
                added = line == "added:";
            } else if added
                && line
                    .trim_start()
                    .starts_with("type: PipeWire:Interface:Link")
            {
                made += 1;
            }
        }
        assert_eq!(made, 2, "links made over the test");
    }
}
