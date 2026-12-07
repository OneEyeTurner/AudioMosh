//! A small client for Discord's local RPC socket: a unix socket on Linux and macOS, a named pipe
//! on Windows. A frame is an opcode and a byte length, both `u32` little-endian, then that many
//! bytes of JSON.
//!
//! Discord is a local process, but on a shared `/tmp` anyone could own the socket path. So every
//! frame is size-capped before anything is allocated for it, replies are trusted for nothing, and
//! only four fields are read from them. The READY reply names the Discord user. None of it is
//! kept, and reply text is cleaned before a debug build prints it. Two events are read as well,
//! and parsed here: a join code (`parse_join_code`) and the user id of a friend who asks to join.
//! Neither is ever printed.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use mosh_engine::RoomTicket;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

use super::activity::Activity;

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

/// Discord's largest reply, READY, is about 1 KiB. A frame over this is not from Discord.
pub const MAX_FRAME: usize = 64 * 1024;
/// Events kept while a command waits for its answer. More are dropped, as Discord's own client
/// library drops join requests past 8.
const MAX_EVENTS: usize = 8;
/// The event Discord sends when the user clicks Join on a friend's profile or invite.
pub const ACTIVITY_JOIN: &str = "ACTIVITY_JOIN";
/// The event Discord sends when a friend asks to join this user's activity.
pub const ACTIVITY_JOIN_REQUEST: &str = "ACTIVITY_JOIN_REQUEST";

/// What Discord tells the app on its own, already parsed.
pub enum Event {
    /// The user clicked Join on a friend's profile or invite, and this is the friend's join code.
    Join(RoomTicket),
    /// A friend asks to join this user's room. Their Discord user id, digits only.
    JoinRequest(String),
}

/// The event in a frame from Discord, if it is one of the two this app reads and it parses.
/// Anything else, malformed or oversized, is no event.
fn event(body: &[u8]) -> Option<Event> {
    let v: Value = serde_json::from_slice(body).ok()?;
    if v.get("cmd")?.as_str()? != "DISPATCH" {
        return None;
    }
    let data = v.get("data")?;
    match v.get("evt")?.as_str()? {
        ACTIVITY_JOIN => {
            let secret = data.get("secret")?.as_str()?;
            mosh_engine::parse_join_code(secret).ok().map(Event::Join)
        }
        ACTIVITY_JOIN_REQUEST => {
            let id = data.get("user")?.get("id")?.as_str()?;
            let snowflake = (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
            snowflake.then(|| Event::JoinRequest(id.to_owned()))
        }
        _ => None,
    }
}

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The connection is gone or cannot be trusted any more. Connect again later.
    Lost(String),
    /// Discord answered the command with an error. The connection still works.
    Refused(String),
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Failure::Lost(e.to_string())
    }
}

#[derive(Debug)]
pub struct Frame {
    pub op: u32,
    pub body: Vec<u8>,
}

/// Takes one whole frame off the front of `buf`, if one is there.
fn take_frame(buf: &mut Vec<u8>) -> Result<Option<Frame>, Failure> {
    let Some((head, rest)) = buf.split_first_chunk::<8>() else {
        return Ok(None);
    };
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > MAX_FRAME {
        return Err(Failure::Lost(format!("a frame of {len} bytes")));
    }
    if rest.len() < len {
        return Ok(None);
    }
    let body = rest[..len].to_vec();
    buf.drain(..8 + len);
    Ok(Some(Frame { op, body }))
}

fn encode(op: u32, body: &Value) -> Vec<u8> {
    let body = body.to_string().into_bytes();
    let mut frame = Vec::with_capacity(8 + body.len());
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    frame
}

/// Text from the socket, safe to print: at most 200 characters, with no control characters that
/// could move a terminal's cursor or change its colors.
fn printable(s: &str) -> String {
    s.chars()
        .take(200)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// The fields of a reply that matter here. Anything else in it is ignored and dropped.
struct Reply {
    cmd: Option<String>,
    evt: Option<String>,
    nonce: Option<String>,
    message: Option<String>,
}

fn reply(body: &[u8]) -> Result<Reply, Failure> {
    let v: Value = serde_json::from_slice(body)
        .map_err(|_| Failure::Lost("a frame that is not JSON".into()))?;
    let text = |v: &Value| v.as_str().map(str::to_owned);
    Ok(Reply {
        cmd: v.get("cmd").and_then(text),
        evt: v.get("evt").and_then(text),
        nonce: v.get("nonce").and_then(text),
        message: v.get("data").and_then(|d| d.get("message")).and_then(text),
    })
}

/// Why Discord closed: its CLOSE frame carries a code and a message, such as an unknown app id.
fn close_reason(body: &[u8]) -> String {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let code = v.get("code").and_then(Value::as_i64).unwrap_or(0);
    let message = printable(v.get("message").and_then(Value::as_str).unwrap_or(""));
    format!("Discord closed the connection ({code} {message})")
}

/// One connection to Discord that has finished the handshake.
pub struct Conn {
    io: Box<dyn Io>,
    buf: Vec<u8>,
    nonce: u64,
    /// Events that arrived while a command waited for its answer, oldest first.
    events: VecDeque<Event>,
}

impl Conn {
    async fn send(&mut self, op: u32, body: &Value) -> io::Result<()> {
        self.io.write_all(&encode(op, body)).await?;
        self.io.flush().await
    }

    /// The next frame. Cancel-safe, so it can wait in a `select!`: bytes read before a cancel stay
    /// in the buffer, and only a whole frame leaves it.
    pub async fn next_frame(&mut self) -> Result<Frame, Failure> {
        loop {
            if let Some(f) = take_frame(&mut self.buf)? {
                return Ok(f);
            }
            self.buf.reserve(4096);
            if self.io.read_buf(&mut self.buf).await? == 0 {
                return Err(Failure::Lost("Discord closed the connection".into()));
            }
        }
    }

    /// Answers a frame that arrived while nothing was asked: a PING gets its PONG, and a CLOSE
    /// ends the connection. An event is kept for [`Conn::take_event`].
    pub async fn idle(&mut self, f: Frame) -> Result<(), Failure> {
        match f.op {
            OP_PING => {
                let body = serde_json::from_slice(&f.body).unwrap_or(Value::Null);
                Ok(self.send(OP_PONG, &body).await?)
            }
            OP_CLOSE => Err(Failure::Lost(close_reason(&f.body))),
            OP_FRAME => {
                self.keep(&f.body);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Keeps the event in `body`, if it is one, while fewer than [`MAX_EVENTS`] wait.
    fn keep(&mut self, body: &[u8]) {
        if self.events.len() < MAX_EVENTS
            && let Some(e) = event(body)
        {
            self.events.push_back(e);
        }
    }

    /// Sends the handshake and waits for READY.
    pub async fn handshake(io: Box<dyn Io>, app_id: &str) -> Result<Self, Failure> {
        let mut c = Conn {
            io,
            buf: Vec::new(),
            nonce: 0,
            events: VecDeque::new(),
        };
        c.send(OP_HANDSHAKE, &json!({ "v": 1, "client_id": app_id }))
            .await?;
        loop {
            let f = c.next_frame().await?;
            if f.op != OP_FRAME {
                c.idle(f).await?;
                continue;
            }
            let r = reply(&f.body)?;
            if r.cmd.as_deref() == Some("DISPATCH") && r.evt.as_deref() == Some("READY") {
                return Ok(c);
            }
        }
    }

    /// The oldest event that arrived while a command waited, or that [`Conn::idle`] read.
    pub fn take_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// Asks Discord to send `evt` (`ACTIVITY_JOIN` or `ACTIVITY_JOIN_REQUEST`) from now on.
    pub async fn subscribe(&mut self, evt: &str) -> Result<(), Failure> {
        self.command("SUBSCRIBE", Some(evt), None).await
    }

    /// Lets the friend `user` in (`yes`), which hands them the join code, or turns them away.
    pub async fn answer(&mut self, user: &str, yes: bool) -> Result<(), Failure> {
        let cmd = match yes {
            true => "SEND_ACTIVITY_JOIN_INVITE",
            false => "CLOSE_ACTIVITY_JOIN_REQUEST",
        };
        self.command(cmd, None, Some(json!({ "user_id": user })))
            .await
    }

    /// Shows `activity`, or clears what this connection shows with `None`, and waits for
    /// Discord's answer.
    pub async fn set_activity(&mut self, activity: Option<&Activity>) -> Result<(), Failure> {
        let args = json!({ "pid": std::process::id(), "activity": activity });
        self.command("SET_ACTIVITY", None, Some(args)).await
    }

    /// Sends one command and waits for the answer with its nonce. Events that come meanwhile are
    /// kept.
    async fn command(
        &mut self,
        cmd: &str,
        evt: Option<&str>,
        args: Option<Value>,
    ) -> Result<(), Failure> {
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        let mut body = json!({ "cmd": cmd, "nonce": nonce });
        if let Some(evt) = evt {
            body["evt"] = json!(evt);
        }
        if let Some(args) = args {
            body["args"] = args;
        }
        self.send(OP_FRAME, &body).await?;
        loop {
            let f = self.next_frame().await?;
            if f.op != OP_FRAME {
                self.idle(f).await?;
                continue;
            }
            let r = reply(&f.body)?;
            if r.nonce.as_deref() != Some(nonce.as_str()) {
                self.keep(&f.body);
                continue;
            }
            return match r.evt.as_deref() {
                Some("ERROR") => Err(Failure::Refused(printable(&r.message.unwrap_or_default()))),
                _ => Ok(()),
            };
        }
    }
}

#[cfg(unix)]
async fn open(addr: &std::path::Path) -> io::Result<Box<dyn Io>> {
    Ok(Box::new(tokio::net::UnixStream::connect(addr).await?))
}

#[cfg(windows)]
async fn open(addr: &std::path::Path) -> io::Result<Box<dyn Io>> {
    let pipe = tokio::net::windows::named_pipe::ClientOptions::new().open(addr)?;
    Ok(Box::new(pipe))
}

#[cfg(not(any(unix, windows)))]
async fn open(_: &std::path::Path) -> io::Result<Box<dyn Io>> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Connects to the first address where Discord answers the handshake within `op`.
pub async fn connect(addrs: &[PathBuf], app_id: &str, op: Duration) -> Result<Conn, Failure> {
    let mut last = Failure::Lost("Discord is not running".into());
    for addr in addrs {
        let Ok(io) = open(addr).await else { continue };
        match timeout(op, Conn::handshake(io, app_id)).await {
            Ok(Ok(c)) => return Ok(c),
            Ok(Err(e)) => last = e,
            Err(_) => last = Failure::Lost("the handshake timed out".into()),
        }
    }
    Err(last)
}

/// Where Discord may listen, in the order to try, read from the environment through `var`.
///
/// Discord makes `discord-ipc-0`, or the next free number up to 9, in the first of
/// `XDG_RUNTIME_DIR`, `TMPDIR`, `TMP` and `TEMP` that is set, else `/tmp`. The Flatpak and Snap
/// builds make it in their own folder under that directory.
#[cfg(unix)]
pub fn candidates(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    const VARS: [&str; 4] = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"];
    const FOLDERS: [&str; 7] = [
        "",
        "app/com.discordapp.Discord",
        "app/com.discordapp.DiscordCanary",
        ".flatpak/com.discordapp.Discord/xdg-run",
        "app/dev.vencord.Vesktop",
        "snap.discord",
        "snap.discord-canary",
    ];
    let mut bases: Vec<PathBuf> = Vec::new();
    let found = VARS.iter().filter_map(|k| var(k)).filter(|v| !v.is_empty());
    for base in found.map(PathBuf::from).chain([PathBuf::from("/tmp")]) {
        if !bases.contains(&base) {
            bases.push(base);
        }
    }
    let mut out = Vec::new();
    for base in &bases {
        for folder in FOLDERS {
            for i in 0..10 {
                out.push(base.join(folder).join(format!("discord-ipc-{i}")));
            }
        }
    }
    out
}

/// Discord's named pipes, `\\.\pipe\discord-ipc-0` to `-9`.
#[cfg(windows)]
pub fn candidates(_var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    (0..10)
        .map(|i| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{i}")))
        .collect()
}

#[cfg(not(any(unix, windows)))]
pub fn candidates(_var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    Vec::new()
}

/// [`candidates`] for this process's environment.
pub fn discord_addrs() -> Vec<PathBuf> {
    candidates(|k| std::env::var_os(k))
}

/// A stand-in for Discord's socket, for tests on every OS.
#[cfg(test)]
pub mod fake {
    use super::*;

    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    /// A listener at a fresh address. Each `accept` hands over one connection.
    pub struct Server {
        addr: PathBuf,
        #[cfg(unix)]
        listener: tokio::net::UnixListener,
        #[cfg(windows)]
        next: Option<tokio::net::windows::named_pipe::NamedPipeServer>,
    }

    /// A fresh address no server listens on yet.
    pub fn addr(test: &str) -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("mosh-rpc-{test}-{}-{n}", std::process::id());
        #[cfg(unix)]
        let addr = std::env::temp_dir().join(name);
        #[cfg(windows)]
        let addr = PathBuf::from(format!(r"\\.\pipe\{name}"));
        addr
    }

    impl Server {
        pub fn bind(addr: PathBuf) -> Self {
            #[cfg(unix)]
            {
                let _ = std::fs::remove_file(&addr);
                let listener = tokio::net::UnixListener::bind(&addr).unwrap();
                Server { addr, listener }
            }
            #[cfg(windows)]
            {
                let first = tokio::net::windows::named_pipe::ServerOptions::new()
                    .first_pipe_instance(true)
                    .create(&addr)
                    .unwrap();
                Server {
                    addr,
                    next: Some(first),
                }
            }
        }

        pub fn addr(&self) -> PathBuf {
            self.addr.clone()
        }

        /// The next client, within 10 s.
        pub async fn accept(&mut self) -> Peer {
            timeout(Duration::from_secs(10), self.accept_now())
                .await
                .expect("no client connected")
        }

        /// The next client, or `None` if none connects within `wait`.
        pub async fn try_accept(&mut self, wait: Duration) -> Option<Peer> {
            timeout(wait, self.accept_now()).await.ok()
        }

        async fn accept_now(&mut self) -> Peer {
            #[cfg(unix)]
            {
                let (s, _) = self.listener.accept().await.unwrap();
                Peer::new(Box::new(s))
            }
            #[cfg(windows)]
            {
                let server = self.next.as_ref().unwrap();
                server.connect().await.unwrap();
                let fresh = tokio::net::windows::named_pipe::ServerOptions::new()
                    .create(&self.addr)
                    .unwrap();
                let connected = self.next.replace(fresh).unwrap();
                Peer::new(Box::new(connected))
            }
        }
    }

    #[cfg(unix)]
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.addr);
        }
    }

    /// The server's end of one connection.
    pub struct Peer {
        io: Box<dyn Io>,
        buf: Vec<u8>,
    }

    impl Peer {
        fn new(io: Box<dyn Io>) -> Self {
            Peer {
                io,
                buf: Vec::new(),
            }
        }

        pub async fn write(&mut self, op: u32, body: &Value) {
            self.write_raw(&encode(op, body)).await;
        }

        pub async fn write_raw(&mut self, bytes: &[u8]) {
            self.io.write_all(bytes).await.unwrap();
            self.io.flush().await.unwrap();
        }

        /// The next frame within 10 s, or `None` once the client hangs up.
        pub async fn read(&mut self) -> Option<(u32, Value)> {
            timeout(Duration::from_secs(10), async {
                loop {
                    if let Some(f) = take_frame(&mut self.buf).unwrap() {
                        return Some((f.op, serde_json::from_slice(&f.body).unwrap()));
                    }
                    self.buf.reserve(4096);
                    match self.io.read_buf(&mut self.buf).await {
                        Ok(0) | Err(_) => return None,
                        Ok(_) => {}
                    }
                }
            })
            .await
            .expect("the client neither wrote nor hung up")
        }

        /// The next frame, `Some(None)` once the client hangs up, or `None` if nothing comes
        /// within `wait`.
        pub async fn try_read(&mut self, wait: Duration) -> Option<Option<(u32, Value)>> {
            timeout(wait, self.read()).await.ok()
        }

        /// Reads one SET_ACTIVITY and answers it with Discord's ERROR, as for a bad activity.
        pub async fn refuse(&mut self) {
            let (_, cmd) = self.read().await.expect("no command");
            assert_eq!(cmd["cmd"], "SET_ACTIVITY");
            let error = json!({
                "cmd": "SET_ACTIVITY",
                "evt": "ERROR",
                "data": { "code": 4000, "message": "child \"activity\" fails" },
                "nonce": cmd["nonce"],
            });
            self.write(OP_FRAME, &error).await;
        }

        /// Reads the handshake, answers READY as Discord does, and returns the handshake body.
        pub async fn handshake(&mut self) -> Value {
            let (op, body) = self.read().await.expect("no handshake");
            assert_eq!(op, OP_HANDSHAKE);
            let ready = json!({
                "cmd": "DISPATCH",
                "evt": "READY",
                "data": { "v": 1, "user": { "id": "1", "username": "someone" } },
                "nonce": null,
            });
            self.write(OP_FRAME, &ready).await;
            body
        }

        /// Reads one command other than SET_ACTIVITY, answers it as Discord does, and returns it.
        pub async fn command(&mut self) -> Value {
            let (op, cmd) = self.read().await.expect("no command");
            assert_eq!(op, OP_FRAME);
            assert_ne!(cmd["cmd"], "SET_ACTIVITY", "{cmd}");
            let answer = json!({
                "cmd": cmd["cmd"],
                "evt": null,
                "data": { "evt": cmd["evt"] },
                "nonce": cmd["nonce"],
            });
            self.write(OP_FRAME, &answer).await;
            cmd
        }

        /// Sends the event `evt` with `data`, as Discord dispatches it.
        pub async fn dispatch(&mut self, evt: &str, data: Value) {
            let body = json!({ "cmd": "DISPATCH", "evt": evt, "data": data, "nonce": null });
            self.write(OP_FRAME, &body).await;
        }

        /// Reads one SET_ACTIVITY, answers it, and returns its `activity` (null for a clear).
        pub async fn activity(&mut self) -> Value {
            let (op, cmd) = self.read().await.expect("no command");
            assert_eq!(op, OP_FRAME);
            assert_eq!(cmd["cmd"], "SET_ACTIVITY");
            assert_eq!(cmd["args"]["pid"], std::process::id());
            let answer = json!({
                "cmd": "SET_ACTIVITY",
                "evt": null,
                "data": cmd["args"]["activity"],
                "nonce": cmd["nonce"],
            });
            self.write(OP_FRAME, &answer).await;
            cmd["args"]["activity"].clone()
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::fake::{Peer, Server, addr};
    use super::*;
    use crate::presence::activity::{self, InRoom};
    use mosh_core::ids::{MemberIdx, PeerAddr, PeerId};
    use mosh_core::room::{RoomState, join};

    const APP: &str = "1234567890123456789";
    const OP: Duration = Duration::from_secs(5);

    fn shown() -> Activity {
        let mut s = RoomState::default();
        join(&mut s, PeerId([1; 32]), "ada".into(), PeerAddr::default()).unwrap();
        activity::activity(true, false, Some(&InRoom::new(7, 1_000, MemberIdx(0), &s))).unwrap()
    }

    async fn pair(test: &str) -> (Conn, Peer, Server) {
        let mut server = Server::bind(addr(test));
        let addrs = [server.addr()];
        let (conn, (peer, hello)) = tokio::join!(connect(&addrs, APP, OP), async {
            let mut p = server.accept().await;
            let hello = p.handshake().await;
            (p, hello)
        });
        assert_eq!(hello, json!({ "v": 1, "client_id": APP }));
        (conn.unwrap(), peer, server)
    }

    #[tokio::test]
    async fn it_handshakes_then_sets_and_clears_the_activity() {
        let (mut conn, mut peer, _server) = pair("set").await;
        let a = shown();
        let (set, got) = tokio::join!(conn.set_activity(Some(&a)), peer.activity());
        assert_eq!(set, Ok(()));
        assert_eq!(got, serde_json::to_value(&a).unwrap());
        let (clear, got) = tokio::join!(conn.set_activity(None), peer.activity());
        assert_eq!(clear, Ok(()));
        assert_eq!(got, Value::Null);
    }

    /// A join code for a made-up host.
    fn code() -> (String, RoomTicket) {
        let ticket = RoomTicket {
            addr: mosh_engine::SecretKey::from_bytes(&[5; 32]).public().into(),
            invite: mosh_core::invite::InviteToken([6; 16]),
        };
        (ticket.join_code(), ticket)
    }

    /// A full ticket, with an address, as no join code has.
    pub(crate) fn full_ticket(ticket: &RoomTicket) -> String {
        let ip = iroh::TransportAddr::Ip("192.0.2.1:4433".parse().unwrap());
        let mut t = ticket.clone();
        t.addr.addrs.insert(ip);
        t.to_string()
    }

    fn dispatch(evt: &str, data: Value) -> Vec<u8> {
        json!({ "cmd": "DISPATCH", "evt": evt, "data": data, "nonce": null })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn join_codes_and_join_requests_are_parsed_where_they_arrive() {
        let (good, ticket) = code();
        let Some(Event::Join(t)) = event(&dispatch(ACTIVITY_JOIN, json!({ "secret": good })))
        else {
            panic!("a good code is not a join");
        };
        assert_eq!((t.addr.id, t.invite), (ticket.addr.id, ticket.invite));
        let full = full_ticket(&ticket);
        let long = "a".repeat(10_000);
        for bad in [
            json!({ "secret": full }),
            json!({ "secret": long }),
            json!({ "secret": 7 }),
            json!({}),
        ] {
            assert!(event(&dispatch(ACTIVITY_JOIN, bad)).is_none());
        }
        let ask = |id: Value| {
            event(&dispatch(
                ACTIVITY_JOIN_REQUEST,
                json!({ "user": { "id": id, "username": "x" } }),
            ))
        };
        let Some(Event::JoinRequest(id)) = ask(json!("123456789012345678")) else {
            panic!("a join request with a user id is not one");
        };
        assert_eq!(id, "123456789012345678");
        for bad in [json!("12a4"), json!(""), json!("1".repeat(21)), json!(12)] {
            assert!(ask(bad).is_none());
        }
        assert!(event(&dispatch("READY", json!({}))).is_none());
        assert!(event(&dispatch("ACTIVITY_SPECTATE", json!({ "secret": good }))).is_none());
        let not_dispatch =
            json!({ "cmd": "SET_ACTIVITY", "evt": ACTIVITY_JOIN, "data": { "secret": good } });
        assert!(event(not_dispatch.to_string().as_bytes()).is_none());
        assert!(event(b"not json").is_none());
    }

    #[tokio::test]
    async fn it_subscribes_and_answers_join_requests() {
        let (mut conn, mut peer, _server) = pair("subscribe").await;
        let (sub, cmd) = tokio::join!(conn.subscribe(ACTIVITY_JOIN), peer.command());
        assert_eq!(sub, Ok(()));
        assert_eq!(
            (cmd["cmd"].as_str(), cmd["evt"].as_str()),
            (Some("SUBSCRIBE"), Some(ACTIVITY_JOIN))
        );
        let (yes, cmd) = tokio::join!(conn.answer("42", true), peer.command());
        assert_eq!(yes, Ok(()));
        assert_eq!(cmd["cmd"], "SEND_ACTIVITY_JOIN_INVITE");
        assert_eq!(cmd["args"], json!({ "user_id": "42" }));
        let (no, cmd) = tokio::join!(conn.answer("43", false), peer.command());
        assert_eq!(no, Ok(()));
        assert_eq!(cmd["cmd"], "CLOSE_ACTIVITY_JOIN_REQUEST");
        assert_eq!(cmd["args"], json!({ "user_id": "43" }));
    }

    #[tokio::test]
    async fn events_that_come_while_a_command_waits_are_kept() {
        let (mut conn, mut peer, _server) = pair("events").await;
        let (good, ticket) = code();
        let a = shown();
        let (set, ()) = tokio::join!(conn.set_activity(Some(&a)), async {
            let (_, cmd) = peer.read().await.unwrap();
            peer.dispatch(ACTIVITY_JOIN_REQUEST, json!({ "user": { "id": "77" } }))
                .await;
            peer.dispatch(ACTIVITY_JOIN, json!({ "secret": good }))
                .await;
            let ok = json!({ "cmd": "SET_ACTIVITY", "evt": null, "nonce": cmd["nonce"] });
            peer.write(OP_FRAME, &ok).await;
        });
        assert_eq!(set, Ok(()));
        assert!(matches!(conn.take_event(), Some(Event::JoinRequest(id)) if id == "77"));
        assert!(matches!(conn.take_event(), Some(Event::Join(t)) if t.invite == ticket.invite));
        assert!(conn.take_event().is_none());
        // One read while idle is kept the same way.
        peer.dispatch(ACTIVITY_JOIN_REQUEST, json!({ "user": { "id": "78" } }))
            .await;
        let f = timeout(OP, conn.next_frame()).await.unwrap().unwrap();
        conn.idle(f).await.unwrap();
        assert!(matches!(conn.take_event(), Some(Event::JoinRequest(id)) if id == "78"));
    }

    #[tokio::test]
    async fn it_skips_addresses_where_nothing_listens() {
        let mut server = Server::bind(addr("skip"));
        let addrs = [addr("nobody"), server.addr()];
        // The peer lives until the client has read READY: a closed pipe may drop unread bytes.
        let (conn, _peer) = tokio::join!(connect(&addrs, APP, OP), async {
            let mut p = server.accept().await;
            p.handshake().await;
            p
        });
        assert!(conn.is_ok());
        let none = connect(&[addr("nobody")], APP, OP).await;
        assert!(matches!(none, Err(Failure::Lost(_))));
    }

    #[tokio::test]
    async fn a_refused_handshake_fails() {
        let mut server = Server::bind(addr("refused"));
        let addrs = [server.addr()];
        let (conn, _peer) = tokio::join!(connect(&addrs, APP, OP), async {
            let mut p = server.accept().await;
            p.read().await.unwrap();
            let close = json!({ "code": 4000, "message": "Invalid Client ID" });
            p.write(OP_CLOSE, &close).await;
            p
        });
        let Err(Failure::Lost(why)) = conn else {
            panic!("connected anyway");
        };
        assert!(why.contains("4000"), "{why}");
    }

    #[tokio::test]
    async fn pings_get_pongs_and_an_error_is_a_refusal() {
        let (mut conn, mut peer, _server) = pair("ping").await;
        let a = shown();
        let (set, ()) = tokio::join!(conn.set_activity(Some(&a)), async {
            let (_, cmd) = peer.read().await.unwrap();
            peer.write(OP_PING, &json!({ "n": 1 })).await;
            assert_eq!(peer.read().await, Some((OP_PONG, json!({ "n": 1 }))));
            // An event and another command's answer come first. Only our nonce answers us.
            let event = json!({ "cmd": "DISPATCH", "evt": "ACTIVITY_JOIN", "data": {} });
            peer.write(OP_FRAME, &event).await;
            let other = json!({ "cmd": "SET_ACTIVITY", "evt": null, "nonce": "other" });
            peer.write(OP_FRAME, &other).await;
            let error = json!({
                "cmd": "SET_ACTIVITY",
                "evt": "ERROR",
                "data": { "code": 4000, "message": "bad activity" },
                "nonce": cmd["nonce"],
            });
            peer.write(OP_FRAME, &error).await;
        });
        assert_eq!(set, Err(Failure::Refused("bad activity".into())));
        // The connection still works after a refusal.
        let (set, _) = tokio::join!(conn.set_activity(Some(&a)), peer.activity());
        assert_eq!(set, Ok(()));
    }

    #[tokio::test]
    async fn a_socket_that_never_says_ready_times_out() {
        let mut server = Server::bind(addr("silent"));
        let addrs = [server.addr()];
        let wait = Duration::from_millis(200);
        let (conn, _peer) = tokio::join!(connect(&addrs, APP, wait), async {
            let mut p = server.accept().await;
            p.read().await.unwrap();
            p
        });
        let Err(Failure::Lost(why)) = conn else {
            panic!("connected without READY");
        };
        assert!(why.contains("timed out"), "{why}");
    }

    #[test]
    fn text_from_the_socket_is_cleaned_before_it_is_printed() {
        let body = json!({ "code": 4000, "message": format!("\u{1b}[2J{}", "x".repeat(10_000)) });
        let why = close_reason(body.to_string().as_bytes());
        assert!(!why.contains('\u{1b}'), "{why}");
        assert!(why.len() < 300, "{}", why.len());
        assert_eq!(printable("a\nb\u{7}c"), "a b c");
    }

    #[tokio::test]
    async fn an_oversized_frame_drops_the_connection() {
        let (mut conn, mut peer, _server) = pair("huge").await;
        let mut head = OP_FRAME.to_le_bytes().to_vec();
        head.extend_from_slice(&(1u32 << 30).to_le_bytes());
        peer.write_raw(&head).await;
        let got = timeout(OP, conn.next_frame()).await.unwrap();
        assert!(matches!(got, Err(Failure::Lost(_))), "{got:?}");
    }

    #[tokio::test]
    async fn a_hang_up_is_a_lost_connection() {
        let (mut conn, peer, _server) = pair("hangup").await;
        drop(peer);
        let got = timeout(OP, conn.next_frame()).await.unwrap();
        assert!(matches!(got, Err(Failure::Lost(_))), "{got:?}");
    }

    #[test]
    fn frames_split_anywhere_reassemble() {
        let bytes = [
            encode(OP_FRAME, &json!({ "a": 1 })),
            encode(OP_PING, &json!(2)),
        ]
        .concat();
        let mut buf = Vec::new();
        let mut got = Vec::new();
        for b in bytes {
            buf.push(b);
            while let Some(f) = take_frame(&mut buf).unwrap() {
                got.push((f.op, serde_json::from_slice::<Value>(&f.body).unwrap()));
            }
        }
        assert_eq!(got, [(OP_FRAME, json!({ "a": 1 })), (OP_PING, json!(2))]);
        assert!(buf.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn it_looks_where_native_flatpak_and_snap_discord_listen() {
        let env = |k: &str| match k {
            "XDG_RUNTIME_DIR" => Some(OsString::from("/run/user/1000")),
            "TMPDIR" => Some(OsString::from("")),
            "TMP" => Some(OsString::from("/tmp")),
            _ => None,
        };
        let all = candidates(env);
        let at = |p: &str| all.iter().position(|c| c == std::path::Path::new(p));
        let native = at("/run/user/1000/discord-ipc-0").unwrap();
        assert_eq!(native, 0);
        let flatpak = at("/run/user/1000/app/com.discordapp.Discord/discord-ipc-0").unwrap();
        let snap = at("/run/user/1000/snap.discord/discord-ipc-0").unwrap();
        let tmp = at("/tmp/discord-ipc-0").unwrap();
        assert!(native < flatpak && flatpak < snap && snap < tmp);
        assert!(at("/run/user/1000/discord-ipc-9").is_some());
        // /tmp is listed once, though TMP names it too, and an empty TMPDIR is skipped.
        let tmps = all.iter().filter(|c| c.starts_with("/tmp")).count();
        assert_eq!(tmps, all.len() / 2);
        // macOS sets only TMPDIR.
        let mac = candidates(|k| (k == "TMPDIR").then(|| OsString::from("/var/folders/x/T/")));
        assert_eq!(
            mac[0],
            std::path::Path::new("/var/folders/x/T/discord-ipc-0")
        );
        assert_eq!(
            candidates(|_| None)[0],
            std::path::Path::new("/tmp/discord-ipc-0")
        );
    }

    #[cfg(windows)]
    #[test]
    fn it_looks_at_discords_named_pipes() {
        let all = candidates(|_| None);
        assert_eq!(all.len(), 10);
        assert_eq!(all[0], std::path::Path::new(r"\\.\pipe\discord-ipc-0"));
    }
}
