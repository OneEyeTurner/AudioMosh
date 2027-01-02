//! `mosh`: host or join a room from the terminal.
//!
//! stdout carries one line from `host` (`ticket: ...`) and nothing else. Logs and state changes
//! go to stderr, and never show the ticket.

mod args;
mod friends;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use args::{Cli, Cmd, Command, Common, QueueItem, VoteFor, parse_command};
use mosh_audio::control::Target;
use mosh_audio::{capture, playback};
use mosh_core::avatar::Avatar;
use mosh_core::chatter::{Cue, Feeling, Say, TYPED_EVERY_MS, Words};
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::invite::InvitePolicy;
use mosh_core::latency::{Heard, Level};
use mosh_core::looks::Looks;
use mosh_core::love::{self, Play};
use mosh_core::monitor::Status;
use mosh_core::progress::Progress;
use mosh_core::remote::{MediaAction, Remote};
use mosh_core::room::{Intent, Mode, Profile, RoomState, SourceInfo, may_enqueue};
use mosh_core::saucer::{Saucer, SaucerLook};
use mosh_core::shot::Shot;
use mosh_core::temper::{Temperament, Tint};
use mosh_engine::fetch::{FetchOptions, MediaUrl, fetch};
use mosh_engine::handoff::{self, Handoff, Journal};
use mosh_engine::playing::{self, Watcher};
use mosh_engine::{
    Handover, LooksTable, Room, RoomEvent, Session, SourceInput, bind, load_or_create_identity,
    parse_invite,
};

/// AppKit sees players start only on the main run loop, so on macOS the CLI runs beside it.
#[cfg(target_os = "macos")]
fn main() -> ExitCode {
    mosh_audio::main_loop::run_beside(start)
}

#[cfg(not(target_os = "macos"))]
fn main() -> ExitCode {
    start()
}

fn start() -> ExitCode {
    // A queued download keeps its file open, and the queue holds up to 200.
    mosh_engine::fetch::raise_open_file_limit();
    let result = tokio::runtime::Runtime::new()
        .context("starting the runtime")
        .and_then(|runtime| runtime.block_on(cli()));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {}", report(&e));
            ExitCode::FAILURE
        }
    }
}

/// A host's close reason ends up in the chain, so each message is escaped like a peer name.
fn report(e: &anyhow::Error) -> String {
    e.chain()
        .map(|cause| cause.to_string().escape_debug().to_string())
        .collect::<Vec<_>>()
        .join("\n  caused by: ")
}

async fn cli() -> Result<()> {
    match Cli::parse_checked().cmd {
        Cmd::Friends {
            friends,
            identity: path,
            relays,
            duration,
            join_invites,
        } => {
            let secret = identity(path.as_ref(), "identity.key")?;
            friends::lobby(&friends, secret, relays.into(), duration, join_invites).await?;
        }
        Cmd::Apps => {
            for a in capture::list_apps()? {
                println!(
                    "{}\t{}\t{}",
                    a.name,
                    a.binary.unwrap_or_default(),
                    a.pid.map(|p| p.to_string()).unwrap_or_default()
                );
            }
        }
        Cmd::Devices => {
            for d in capture::list_input_devices()? {
                println!("input\t{d}");
            }
            for d in playback::list_output_devices()? {
                println!("output\t{d}");
            }
        }
        Cmd::Host {
            mode,
            turns,
            lock_mode,
            invite_expires,
            invite_uses,
            member_invites,
            common,
        } => {
            let says = args::parse_says(&common.say)?;
            args::parse_feel(common.feel.as_deref())?;
            let endpoint = open_endpoint(&common, "identity.key").await?;
            let room = Room::host(endpoint, me(&common)).await?;
            let policy = InvitePolicy {
                ttl_ms: invite_expires.map(|m| m * 60_000),
                max_uses: invite_uses,
                approval: false,
                always_ask: false,
                shared_knocks: false,
            };
            let (_, ticket) = room.invite(policy, None).await?;
            println!("ticket: {ticket}");
            if member_invites {
                friends::let_members_invite(&room).await?;
            }
            if mode != mosh_core::room::ModeKind::Open {
                room.intent(Intent::SetMode(mode));
            }
            if let Some(rule) = turns {
                room.set_turns(rule);
            }
            if lock_mode {
                room.intent(Intent::SetModeLock(true));
            }
            run(room, common, says, Duration::ZERO).await?;
        }
        Cmd::Join {
            mut ticket,
            hold_ms,
            listen_only,
            common,
        } => {
            let says = args::parse_says(&common.say)?;
            args::parse_feel(common.feel.as_deref())?;
            if ticket == "-" {
                ticket.clear();
                std::io::stdin()
                    .read_line(&mut ticket)
                    .context("reading the ticket from stdin")?;
            }
            // Parsed here, not by clap, so a typo never echoes the ticket into a terminal log.
            let ticket = parse_invite(&ticket)?;
            let endpoint = open_endpoint(&common, "join.key").await?;
            let (knocking, knocked) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                if knocked.await.is_ok() {
                    eprintln!("waiting for the host to let you in");
                }
            });
            let me = Profile {
                listen_only,
                ..me(&common)
            };
            let room = Room::join_knocking(endpoint, &ticket, me, Some(knocking)).await?;
            run(room, common, says, Duration::from_millis(hold_ms)).await?;
        }
    }
    Ok(())
}

/// The CLI's name, and the default alien: it has no maker.
fn me(c: &Common) -> Profile {
    Profile::new(name(c), Avatar::default())
}

/// What this member tells the room: the stage mark `--mark` names, the temperament `--chatter`
/// sets, no tint, the laser `--laser` gives, the saucer `--saucer=` and `--saucer-look=` give, and
/// the alien `--look=` gives over the default avatar.
fn looks_of(c: &Common) -> Looks {
    let mine = Looks::new(
        c.mark.unwrap_or_default(),
        c.saucer,
        Temperament::from_chatter(c.chatter),
        Tint::default(),
        c.laser,
    );
    let mine = match &c.look {
        Some(look) => mine.with_alien(look),
        None => mine,
    };
    match &c.saucer_look {
        Some(look) => mine.with_saucer_look(look),
        None => mine,
    }
}

fn name(c: &Common) -> String {
    c.name.clone().unwrap_or_else(default_name)
}

fn default_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "mosh".into())
        .chars()
        .take(mosh_core::wire::MAX_NAME_CHARS)
        .collect()
}

fn config_dir() -> Result<PathBuf> {
    // The XDG spec ignores a relative path, and an empty one would put the key in the working directory.
    let var = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let dir = if cfg!(target_os = "windows") {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
    };
    dir.context("no config directory: pass --identity")
}

/// `join` defaults to its own key file: iroh refuses to connect an endpoint to itself, so a host
/// and a guest on one machine need distinct identities.
async fn open_endpoint(c: &Common, default_key: &str) -> Result<mosh_engine::Endpoint> {
    let secret = identity(c.identity.as_ref(), default_key)?;
    c.friends.answer_from_rooms(&secret)?;
    let endpoint = bind(secret, c.relays.into()).await?;
    if c.friends.pass_service.is_some() {
        friends::announce_endpoint(&endpoint);
    }
    Ok(endpoint)
}

fn identity(path: Option<&PathBuf>, default_key: &str) -> Result<mosh_engine::SecretKey> {
    let path = match path {
        Some(p) => p.clone(),
        None => config_dir()?.join("audiomosh").join(default_key),
    };
    load_or_create_identity(&path)
}

/// Downloads a link on this machine, then queues it like a file. Only the redacted link is shown.
async fn enqueue_link(session: &Session, url: &MediaUrl) -> Result<()> {
    // The queue would refuse the track, so do not download it first.
    let room = session.room();
    may_enqueue(&room.state().borrow(), room.me())
        .map_err(|r| anyhow::anyhow!("cannot queue {}: {r}", url.redacted()))?;
    eprintln!("mosh: fetching {}", url.redacted());
    let fetched = fetch(url, &FetchOptions::default(), |_| {})
        .await
        .with_context(|| format!("cannot fetch {}", url.redacted()))?;
    let title = session.enqueue_fetched(fetched).await?;
    eprintln!("mosh: queued {title}");
    Ok(())
}

/// Names come from peers, so they are escaped: a hostile host can send any state to a guest.
fn describe(s: &RoomState) -> String {
    let who = |k: mosh_core::ids::StreamKey| {
        let name = s.members.get(&k.member).map_or("?", |m| m.name.as_str());
        format!("{}:{}", name.escape_debug(), k.source.0)
    };
    let members: Vec<&str> = s.members.values().map(|m| m.name.as_str()).collect();
    let seats: Vec<String> = s
        .stage
        .iter()
        .map(|seat| {
            let by = seat
                .set_by
                .and_then(|h| s.members.get(&h))
                .map_or_else(String::new, |m| {
                    format!(" by {:?}", m.name.as_str().escape_debug().to_string())
                });
            match s.mode {
                Mode::Multi => format!("{}@{}%{by}", who(seat.key), seat.level),
                _ => who(seat.key),
            }
        })
        .collect();
    let stage = if seats.is_empty() {
        "none".into()
    } else {
        seats.join(",")
    };
    let host = host_name(s);
    let locked = if s.mode_locked { " (locked)" } else { "" };
    format!(
        "host {host:?}, members {members:?}, mode {:?}{locked}, stage {stage}",
        s.mode
    )
}

/// An avatar option by the name serde writes for it: the variant in camelCase, as `pointyEars`.
fn option(o: impl std::fmt::Debug) -> String {
    let v = format!("{o:?}");
    let mut c = v.chars();
    c.next()
        .map(|f| f.to_ascii_lowercase().to_string() + c.as_str())
        .unwrap_or_default()
}

/// Each member's alien, by option name: `aliens: "ada"=bean/three/googly/…`. A peer's alien is
/// eight checked choices, so only the name needs escaping.
fn describe_aliens(s: &RoomState) -> String {
    let aliens: Vec<String> = s
        .members
        .values()
        .map(|m| {
            let a = &m.avatar;
            let names = [
                option(a.head),
                option(a.eyes),
                option(a.look),
                option(a.mouth),
                option(a.top),
                option(a.extra),
                option(a.skin),
                option(a.backdrop),
            ];
            format!("\"{}\"={}", m.name.escape_debug(), names.join("/"))
        })
        .collect();
    format!("aliens: {}", aliens.join(" "))
}

/// Each member's alien as the app draws it, as its look's 19 bytes: `looks: "ada"=9,1,…`.
fn describe_looks(s: &RoomState, table: &mosh_engine::LooksTable) -> String {
    let looks: Vec<String> = s
        .members
        .iter()
        .map(|(idx, m)| {
            let look = mosh_core::looks::alien(table.get(idx), m.avatar);
            let bytes: Vec<String> = look.bytes().iter().map(u8::to_string).collect();
            format!("\"{}\"={}", m.name.escape_debug(), bytes.join(","))
        })
        .collect();
    format!("looks: {}", looks.join(" "))
}

/// Each member's saucer with every part, as its look's 13 bytes: `saucers: "ada"=0,0,0,…`.
fn describe_saucers(s: &RoomState, table: &mosh_engine::LooksTable) -> String {
    let saucers: Vec<String> = s
        .members
        .iter()
        .map(|(idx, m)| {
            let look = table.get(idx).map_or_else(
                || SaucerLook::from_old(Saucer::from_alien(&m.avatar)),
                |l| l.saucer_look(&m.avatar),
            );
            let bytes: Vec<String> = look.bytes().iter().map(u8::to_string).collect();
            format!("\"{}\"={}", m.name.escape_debug(), bytes.join(","))
        })
        .collect();
    format!("saucers: {}", saucers.join(" "))
}

/// The members who love the song on stage: `fans: "ada" "guest"`, or `fans: none`.
fn describe_fans(s: &RoomState) -> String {
    let fans: Vec<String> = s
        .members
        .values()
        .filter(|m| m.loves_current)
        .map(|m| format!("\"{}\"", m.name.escape_debug()))
        .collect();
    if fans.is_empty() {
        "fans: none".into()
    } else {
        format!("fans: {}", fans.join(" "))
    }
}

/// Each member's on-stage mark by name: `marks: "ada"=partyHat "bo"=ring`. A member the table
/// does not list wears the ring. Marks are checked bytes, so only the name needs escaping.
fn describe_marks(s: &RoomState, looks: &LooksTable) -> String {
    let marks: Vec<String> = s
        .members
        .iter()
        .map(|(who, m)| {
            let mark = looks.get(who).map(Looks::stage_mark).unwrap_or_default();
            format!("\"{}\"={}", m.name.escape_debug(), mark.name())
        })
        .collect();
    format!("marks: {}", marks.join(" "))
}

fn host_name(s: &RoomState) -> String {
    s.members
        .get(&s.host)
        .map_or_else(String::new, |m| m.name.clone())
}

async fn run(room: Room, c: Common, says: Vec<Words>, hold: Duration) -> Result<()> {
    if matches!(c.output, args::OutputSpec::Device(_)) && capture::discord_share_active() {
        eprintln!(
            "warning: a Discord screen share with audio may be capturing every output stream, \
             so the call would hear this room"
        );
    }
    if cfg!(target_os = "windows") && c.publish.contains(&args::Publish::Everything) {
        eprintln!(
            "warning: Windows can leave out only AudioMosh, so sharing everything also shares \
             Discord, and the room hears the call's voices"
        );
    }
    let session = Session::start(room, c.output.clone().into()).await?;
    session.listen(c.listen.clone());
    session.set_hold(hold);
    let mut hearing = session.hear_with_room();
    if let Some(nudge_ms) = c.hear_with_room {
        session.set_hear_with_room(true, nudge_ms);
    }
    for (i, p) in c.publish.iter().enumerate() {
        let input = match (p.target(), p) {
            (Some(t), _) => SourceInput::Capture(t),
            (None, args::Publish::Tone(hz)) => SourceInput::Tone { hz: *hz },
            (None, _) => unreachable!("only tones have no capture target"),
        };
        let info = SourceInfo {
            label: p
                .label()
                .chars()
                .take(mosh_core::wire::MAX_LABEL_CHARS)
                .collect(),
            kind: p.kind(),
            remote: Remote {
                can: Default::default(),
                guests: c.let_room_press,
            },
        };
        if let Err(e) = session.publish(SourceId(i as u8), info, input).await {
            // Leave with a Bye, so the host does not keep this member until the idle timeout.
            session.close().await;
            return Err(e);
        }
    }
    let targets: Vec<(SourceId, Target)> = c
        .publish
        .iter()
        .enumerate()
        .filter_map(|(i, p)| Some((SourceId(i as u8), Target::of(p.target().as_ref()?)?)))
        .collect();
    let watcher = Watcher::new(Arc::new(playing::System), session.announce_playing());
    if c.show_playing {
        for (source, target) in &targets {
            watcher.track(*source, target.clone(), true);
        }
    }
    let (keys, _) = Handoff::start(
        session.handoff_me(),
        session.room().state(),
        Arc::new(handoff::System),
        Journal::in_memory(),
    );
    let keys = Arc::new(keys.with_announce(session.announce_can()));
    for (source, target) in targets {
        keys.track(source, target, c.handoff);
    }
    if let Some(presses) = session.take_presses() {
        tokio::spawn(handoff::serve(presses, keys.clone()));
    }
    let mut lines = if c.keys_from_stdin {
        stdin_lines()
    } else {
        tokio::sync::mpsc::channel(1).1
    };

    let mut stop = std::pin::pin!(stop_signal());
    if c.queue.iter().any(|q| matches!(q, QueueItem::Link(_))) {
        std::thread::spawn(mosh_engine::fetch::sweep_stale_downloads);
    }
    let queue_all = async {
        for item in &c.queue {
            match item {
                QueueItem::File(path) => session.enqueue(path).await?,
                QueueItem::Link(url) => enqueue_link(&session, url).await?,
            }
        }
        anyhow::Ok(())
    };
    // Ctrl-C during a download drops it, which deletes its file and ends yt-dlp.
    let queued = tokio::select! {
        r = queue_all => r,
        () = &mut stop => {
            watcher.close();
            keys.close().await;
            session.close().await;
            return Ok(());
        }
    };
    if let Err(e) = queued {
        watcher.close();
        keys.close().await;
        session.close().await;
        return Err(e);
    }
    if c.play_queue {
        let me = session.room().me();
        session.room().intent(Intent::TakeStage(StreamKey {
            member: me,
            source: SourceId::QUEUE,
        }));
    }
    if let Some(vote) = c.vote {
        let key = match vote {
            VoteFor::OwnQueue => StreamKey {
                member: session.room().me(),
                source: SourceId::QUEUE,
            },
            VoteFor::Stream(key) => key,
        };
        session.room().intent(Intent::Vote(Some(key)));
    }

    let mut state = session.room().state();
    let mut songs = session.room().playing();
    let mut progress = session.room().progress();
    let mut table = session.room().looks();
    let mut shots = session.room().shots();
    let mut at_work = session.room().at_work();
    let mut delays = session.room().delays();
    let mut said_latency = HashMap::new();
    session.room().set_busy(c.menu);
    // What the progress lines last said, per share.
    let mut told = mosh_engine::Progresses::new();
    // Format before printing: a borrow held across a blocked stderr write stalls the host's room.
    let (line, mut aliens, mut fans, mut looks, mut saucers, mut marks) = {
        let s = state.borrow_and_update();
        let t = table.borrow_and_update();
        (
            describe(&s),
            describe_aliens(&s),
            describe_fans(&s),
            describe_looks(&s, &t),
            describe_saucers(&s, &t),
            describe_marks(&s, &t),
        )
    };
    eprintln!("joined as member {}: {line}", session.room().me().0);
    eprintln!("{aliens}");
    eprintln!("{fans}");
    eprintln!("{looks}");
    eprintln!("{saucers}");
    eprintln!("{marks}");
    let mut loved = None;
    if c.love {
        love_new_play(session.room(), &mut loved);
    }
    // The alien and the words borrow the room, so they end before the session closes.
    let outcome = {
        let room = session.room();
        room.set_looks(looks_of(&c));
        let roll = c.chatter_roll.map_or_else(
            || Box::new(rand::random) as Box<dyn FnMut() -> u32 + Send>,
            |r| Box::new(move || r),
        );
        let mut chat = std::pin::pin!(mosh_engine::chatter::run(
            room,
            &session,
            || Temperament::from_chatter(c.chatter),
            roll,
            |bubble| {
                let line = describe_bubble(&room.state().borrow(), bubble);
                eprintln!("{line}");
            },
        ));
        let feel = args::parse_feel(c.feel.as_deref())?;
        // What `--react` and `--say` ask for, once: reactions at once, words 5 s apart.
        for r in &c.react {
            room.say(Say::React(*r), Feeling::Plain);
        }
        let mut says = std::pin::pin!(async {
            for (i, w) in says.iter().enumerate() {
                if i > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(TYPED_EVERY_MS + 100))
                        .await;
                }
                room.say(Say::Typed(w.clone()), feel);
            }
            std::future::pending::<()>().await
        });
        let mut invite = std::pin::pin!(async {
            if let Some(friend) = c.invite_friend {
                match friends::invite(room, friend).await {
                    Ok(()) => eprintln!("invited friend {friend}"),
                    Err(e) => eprintln!("could not invite friend {friend}: {}", report(&e)),
                }
            }
            std::future::pending::<()>().await
        });
        let mut sleep = std::pin::pin!(async {
            match c.duration {
                Some(d) => tokio::time::sleep(d).await,
                None => std::future::pending().await,
            }
        });
        let mut outcome = Ok(());
        loop {
            tokio::select! {
                _ = &mut stop => break,
                _ = &mut sleep => break,
                () = &mut chat => break,
                () = &mut says => {}
                () = &mut invite => {}
                ev = session.room().next_event() => match ev {
                    Some(RoomEvent::Rejected(r)) => eprintln!("host refused: {r}"),
                    Some(RoomEvent::HostChanged { from, how }) => {
                        let host = host_name(&state.borrow());
                        match (from, how) {
                            (Some(from), Handover::Left) => eprintln!("{from:?} left. {host:?} is hosting now."),
                            (Some(from), Handover::Lost) => eprintln!("Lost {from:?}. {host:?} is hosting now."),
                            (Some(from), Handover::Stayed) => eprintln!("{from:?} handed the room to {host:?}."),
                            (None, _) => eprintln!("{host:?} is hosting now."),
                        }
                        // The old host's invites ended with it, so a new host makes one, as the app does.
                        if session.room().is_host() {
                            match session.room().invite(InvitePolicy::OPEN, None).await {
                                Ok((_, ticket)) => println!("ticket: {ticket}"),
                                Err(e) => eprintln!("could not make an invite: {e:#}"),
                            }
                        }
                    }
                    Some(RoomEvent::AdmitFailed { name, reason }) => {
                        eprintln!("could not admit {}: {reason}", name.escape_debug());
                    }
                    Some(RoomEvent::Loved { name, title }) => eprintln!("{name:?} loved {title:?}"),
                    Some(RoomEvent::FriendJoined { device, .. }) => {
                        eprintln!("a friend walked in from device {}", mosh_core::invite::fingerprint(&device));
                    }
                    Some(RoomEvent::FriendHere { .. }) => {}
                    Some(RoomEvent::Reconnecting) => eprintln!("Reconnecting…"),
                    Some(RoomEvent::Reconnected) => eprintln!("Reconnected."),
                    Some(RoomEvent::Kicked) => { outcome = Err(anyhow::anyhow!("kicked from the room")); break }
                    Some(RoomEvent::Ended) => { outcome = Err(anyhow::anyhow!("the host ended the room")); break }
                    Some(RoomEvent::Disconnected(why)) => { outcome = Err(anyhow::anyhow!("disconnected: {why}")); break }
                    Some(RoomEvent::Pressed { key, action, result }) => {
                        eprintln!("pressed {action:?} on {}:{}: {result:?}", key.member.0, key.source.0);
                    }
                    None => break,
                },
                r = state.changed() => {
                    if r.is_err() { break }
                    let (line, now, now_fans, now_looks, now_saucers, now_marks) = {
                        let s = state.borrow_and_update();
                        let t = table.borrow();
                        (describe(&s), describe_aliens(&s), describe_fans(&s), describe_looks(&s, &t), describe_saucers(&s, &t), describe_marks(&s, &t))
                    };
                    eprintln!("{line}");
                    // Only when an alien changed, joined or left, so the log stays readable.
                    if now != aliens {
                        eprintln!("{now}");
                        aliens = now;
                    }
                    if now_looks != looks {
                        eprintln!("{now_looks}");
                        looks = now_looks;
                    }
                    if now_saucers != saucers {
                        eprintln!("{now_saucers}");
                        saucers = now_saucers;
                    }
                    // Likewise only when someone starts or stops loving the song on stage.
                    if now_fans != fans {
                        eprintln!("{now_fans}");
                        fans = now_fans;
                    }
                    // And only when a mark changed, or a member joined or left.
                    if now_marks != marks {
                        eprintln!("{now_marks}");
                        marks = now_marks;
                    }
                    if c.love { love_new_play(session.room(), &mut loved) }
                }
                Some(line) = lines.recv() => command(&session, &line),
                r = table.changed() => {
                    if r.is_err() { break }
                    let (now_looks, now_saucers, now_marks) = {
                        let (s, t) = (state.borrow(), table.borrow_and_update());
                        (describe_looks(&s, &t), describe_saucers(&s, &t), describe_marks(&s, &t))
                    };
                    if now_looks != looks {
                        eprintln!("{now_looks}");
                        looks = now_looks;
                    }
                    if now_saucers != saucers {
                        eprintln!("{now_saucers}");
                        saucers = now_saucers;
                    }
                    if now_marks != marks {
                        eprintln!("{now_marks}");
                        marks = now_marks;
                    }
                }
                r = songs.changed() => {
                    if r.is_err() { break }
                    let lines = describe_songs(&songs.borrow_and_update());
                    eprintln!("{lines}");
                    if c.love { love_new_play(session.room(), &mut loved) }
                }
                r = progress.changed() => {
                    if r.is_err() { break }
                    let now = progress.borrow_and_update().clone();
                    let lines = {
                        let s = state.borrow();
                        progress_news(&told, &now)
                            .map(|(k, p)| describe_progress(&s, k, p))
                            .collect::<Vec<_>>()
                    };
                    for line in lines {
                        eprintln!("{line}");
                    }
                    told = now;
                }
                shot = shots.recv() => match shot {
                    Ok(shot) => {
                        let line = describe_shot(&state.borrow(), &shot);
                        eprintln!("{line}");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        eprintln!("missed {n} shots");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                r = at_work.changed() => {
                    if r.is_err() { break }
                    let line = describe_at_work(&state.borrow(), &at_work.borrow_and_update());
                    eprintln!("{line}");
                }
                r = hearing.changed() => {
                    if r.is_err() { break }
                    eprintln!("{}", describe_hearing(&hearing.borrow_and_update()));
                }
                r = delays.changed() => {
                    if r.is_err() { break }
                    let lines = latency_lines(
                        &state.borrow(),
                        &delays.borrow_and_update(),
                        &mut said_latency,
                    );
                    for line in lines {
                        eprintln!("{line}");
                    }
                }
            }
        }
        outcome
    };
    watcher.close();
    keys.close().await;
    eprintln!("leaving: {:?}", session.stats());
    session.close().await;
    outcome
}

/// With `--love`: favorites the play on stage once, when it is new: tells the room this member
/// loves it, and its owner too when that is another member.
fn love_new_play(room: &Room, last: &mut Option<Play>) {
    let Some(play) = room.stage_plays().into_iter().next() else {
        return;
    };
    if last.replace(play) == Some(play) {
        return;
    }
    if !room.love_current(Some(play)) {
        // The room is busy: try again at the next change.
        *last = None;
        return;
    }
    let owner = love::owner(&room.state().borrow(), play);
    if owner.is_some_and(|o| o != room.me()) {
        room.love(play);
        eprintln!("loved the song on stage");
    }
}

fn command(session: &Session, line: &str) {
    let command = match parse_command(line) {
        Ok(c) => c,
        Err(e) => return eprintln!("{e}"),
    };
    let room = session.room();
    let me = room.me();
    let own = |source| StreamKey { member: me, source };
    match command {
        Command::Press(action) => press(room, action),
        Command::JoinStage(source) => {
            let source = source.or_else(|| first_share(&room.state().borrow(), me));
            let key = own(source.unwrap_or(SourceId::QUEUE));
            room.intent(Intent::TakeStage(key));
            eprintln!("asked for a seat with {}", source_name(key.source));
        }
        Command::LeaveStage(source) => {
            let key = match source {
                Some(source) => Some(own(source)),
                None => room.state().borrow().seat_of(me).map(|s| s.key),
            };
            match key {
                Some(key) => {
                    room.intent(Intent::LeaveStage(key));
                    eprintln!("asked to leave the stage with {}", source_name(key.source));
                }
                None => eprintln!("no seat of your own to leave"),
            }
        }
        Command::SeatLevel { key, level } => {
            room.intent(Intent::SetSeatLevel { key, level });
            eprintln!(
                "asked for seat {}:{} at {level}%",
                key.member.0, key.source.0
            );
        }
        Command::StageLevel { gain } => {
            session.set_stage_gain(gain);
            eprintln!("stage level {}%", (session.stage_gain() * 100.0).round());
        }
        Command::Mode(kind) => {
            room.intent(Intent::SetMode(kind));
            eprintln!("asked for mode {kind:?}");
        }
        Command::LockMode(locked) => {
            room.intent(Intent::SetModeLock(locked));
            let ask = if locked { "lock" } else { "unlock" };
            eprintln!("asked to {ask} the mode");
        }
    }
}

fn first_share(s: &RoomState, member: mosh_core::ids::MemberIdx) -> Option<SourceId> {
    s.members
        .get(&member)?
        .sources
        .keys()
        .copied()
        .find(|id| *id != SourceId::QUEUE)
}

fn source_name(source: SourceId) -> String {
    if source == SourceId::QUEUE {
        "its queue".into()
    } else {
        format!("share {}", source.0)
    }
}

fn press(room: &Room, action: MediaAction) {
    let stage = room.state().borrow().first_seat();
    let Some(key) = stage else {
        return eprintln!("nothing is on stage to press {action:?} on");
    };
    if let Err(e) = room.press(key, action) {
        eprintln!("could not press {action:?}: {e}");
    }
}

/// Lines from stdin, read on a plain thread: a read on tokio's stdin blocks the runtime's exit
/// until the next line comes.
fn stdin_lines() -> tokio::sync::mpsc::Receiver<String> {
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { return };
            if tx.blocking_send(line).is_err() {
                return;
            }
        }
    });
    rx
}

/// One bubble the room showed, without what it says: the CLI never prints a member's words.
/// Quips and answers are named by their ids, which index the tables in `mosh_core::chatter`.
/// Typed words name the feeling they came in.
fn describe_bubble(s: &RoomState, bubble: &mosh_engine::Bubble) -> String {
    let said = &bubble.said;
    let name = s.members.get(&said.from).map_or("?", |m| m.name.as_str());
    let what = match &said.say {
        Say::Typed(w) => format!(
            "words ({} graphemes) feeling={}",
            w.len(),
            bubble.feeling.name()
        ),
        Say::Quip(q) => {
            let (cue, line): (Cue, u8) = (*q).into();
            format!("quip {} {line}", cue.name())
        }
        Say::Reply(r) => {
            let (to, line): (u64, u16) = (*r).into();
            format!("reply to {to} line {line}")
        }
        Say::React(r) => format!("react {}", r.name()),
    };
    format!("bubble {} from {name:?}: {what}", said.id)
}

/// One laser: who shot, and the `data-aim` name of what it hit.
fn describe_shot(s: &RoomState, shot: &Shot) -> String {
    let name = s.members.get(&shot.from).map_or("?", |m| m.name.as_str());
    format!("shot from {name:?}: {}", shot.target)
}

/// Who works in which menu, on one line.
fn describe_at_work(s: &RoomState, at_work: &mosh_engine::AtWork) -> String {
    if at_work.is_empty() {
        return "at work: nobody".into();
    }
    let each: Vec<String> = at_work
        .iter()
        .map(|(m, menu)| {
            let name = s.members.get(m).map_or("?", |m| m.name.as_str());
            format!("{name:?} in {}", menu.name())
        })
        .collect();
    format!("at work: {}", each.join(", "))
}

/// The switch of `--hear-with-room` is always on, so an idle monitor waits for the stage.
fn describe_hearing(status: &Status) -> String {
    match status {
        Status::On { heard_ms, .. } => format!("hear-with-room on {heard_ms} ms"),
        Status::Idle => "hear-with-room off: your share is not on stage".into(),
        Status::Blocked(why) => format!("hear-with-room off: {why}"),
    }
}

fn latency_lines(
    s: &RoomState,
    table: &mosh_engine::Delays,
    said: &mut HashMap<MemberIdx, LatencySaid>,
) -> Vec<String> {
    said.retain(|m, _| table.iter().any(|(t, _)| t == m));
    let mut lines = Vec::new();
    for (m, delay) in table {
        let heard = delay.heard();
        let shown = LatencySaid {
            level: heard.level_after(said.get(m).map(|s| s.level)),
            network_only: matches!(heard, Heard::Network(_)),
        };
        if said.insert(*m, shown) == Some(shown) {
            continue;
        }
        let name = s.members.get(m).map_or("?", |m| m.name.as_str());
        let network = if shown.network_only { " network" } else { "" };
        lines.push(format!(
            "latency {name:?} {} {} ms{network}",
            shown.level.name(),
            heard.ms()
        ));
    }
    lines
}

#[derive(Clone, Copy, PartialEq)]
struct LatencySaid {
    level: Level,
    network_only: bool,
}

/// What each share in the room plays, one line each. Titles are quoted and escaped like names.
fn describe_songs(shown: &mosh_core::playing::Shown) -> String {
    if shown.is_empty() {
        return "playing: nothing".into();
    }
    let lines: Vec<String> = shown
        .iter()
        .map(|(k, p)| {
            let art = p
                .art
                .as_ref()
                .map_or_else(String::new, |a| format!(" (art {} bytes)", a.0.len()));
            let paused = if p.paused { " (paused)" } else { "" };
            format!(
                "playing on {}:{}: {:?} by {:?}{art}{paused}",
                k.member.0, k.source.0, p.title, p.artist
            )
        })
        .collect();
    lines.join("\n")
}

/// The shares whose progress changed from `told` to `now`, with where each stands now, or `None`
/// for one that shows none any more.
fn progress_news<'a>(
    told: &'a mosh_engine::Progresses,
    now: &'a mosh_engine::Progresses,
) -> impl Iterator<Item = (StreamKey, Option<Progress>)> + 'a {
    let changed = now
        .iter()
        .filter(|(k, t)| told.get(k) != Some(t))
        .map(|(k, t)| (*k, Some(t.now())));
    let gone = told
        .keys()
        .filter(|k| !now.contains_key(k))
        .map(|k| (*k, None));
    changed.chain(gone)
}

/// One share's progress, as `progress ada/1 1:12 of 3:20 playing`. The name is escaped like the
/// other lines that print one.
fn describe_progress(s: &RoomState, k: StreamKey, p: Option<Progress>) -> String {
    let name = s.members.get(&k.member).map_or("?", |m| m.name.as_str());
    let who = format!("{}/{}", name.escape_debug(), k.source.0);
    match p {
        Some(p) => {
            let state = if p.paused { "paused" } else { "playing" };
            format!(
                "progress {who} {} of {} {state}",
                clock(p.at_ms),
                clock(p.length_ms)
            )
        }
        None => format!("progress {who} none"),
    }
}

/// `m:ss`, or `h:mm:ss` from an hour on.
fn clock(ms: u32) -> String {
    let secs = ms / 1000;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let Ok(mut term) = signal(SignalKind::terminate()) else {
            return tokio::signal::ctrl_c().await.unwrap_or(());
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use mosh_core::ids::{MemberIdx, PeerId, StreamKey};
    use mosh_core::room::{Member, Seat};

    #[test]
    fn hearing_says_how_late_or_why_not() {
        use mosh_core::monitor::{Blocked, Refusal};
        let refused = Blocked::Refused(Refusal::DiscordShare);
        let on = Status::On {
            heard_ms: 320,
            at_floor: false,
        };
        for (status, line) in [
            (on, "on 320 ms"),
            (Status::Idle, "off: your share is not on stage"),
            (
                Status::Blocked(refused),
                "off: a Discord screen share with audio is on",
            ),
        ] {
            assert_eq!(describe_hearing(&status), format!("hear-with-room {line}"));
        }
    }

    #[test]
    fn join_tells_the_room_its_look_and_chatter() {
        let common = |argv: &[&str]| match Cli::try_parse_from(argv).unwrap().cmd {
            Cmd::Join { common, .. } => common,
            _ => panic!("not a join"),
        };
        let avatar = Avatar::default();
        let worn = common(&[
            "mosh",
            "join",
            "-",
            "--chatter",
            "lively",
            "--laser",
            "4,3",
            "--look=12,1,5,3,7,2,3,5,4,2,3,28,150,60,90,120,170,10,199",
        ]);
        let sent = looks_of(&worn);
        assert_eq!(
            mosh_core::looks::alien(Some(&sent), avatar),
            worn.look.unwrap()
        );
        assert_ne!(worn.look.unwrap(), mosh_core::look::Look::from_old(avatar));
        assert_eq!(sent.temperament(), Temperament::from_chatter(worn.chatter));
        assert_eq!(sent.tint(), Tint::default());
        assert_eq!(sent.laser(), worn.laser);
        let plain = common(&["mosh", "join", "-"]);
        assert_eq!(
            mosh_core::looks::alien(Some(&looks_of(&plain)), avatar),
            mosh_core::look::Look::from_old(avatar)
        );
    }

    #[test]
    fn a_latency_line_goes_out_when_a_level_shows_or_changes() {
        use mosh_core::latency::Delay;
        let member = |name: &str| Member {
            peer: PeerId([0; 32]),
            name: name.into(),
            sources: Default::default(),
            vote: None,
            joined: 0,
            addr: Default::default(),
            away_until: None,
            avatar: Default::default(),
            loves_current: false,
            listen_only: false,
            verified: false,
            loves_seat: None,
            legacy_queue: false,
        };
        let s = RoomState {
            members: [
                (MemberIdx(1), member("ann")),
                (MemberIdx(2), member("bo\x1b")),
            ]
            .into(),
            ..Default::default()
        };
        let row = |m, rtt_ms, own_ms| (MemberIdx(m), Delay { rtt_ms, own_ms });
        let mut said = HashMap::new();
        let lines = latency_lines(
            &s,
            &vec![row(1, 40, Some(260)), row(2, 40, None)],
            &mut said,
        );
        assert_eq!(
            lines,
            [
                "latency \"ann\" good 280 ms",
                "latency \"bo\\u{1b}\" good 20 ms network"
            ]
        );
        let same = vec![row(1, 60, Some(300)), row(2, 40, None)];
        assert_eq!(latency_lines(&s, &same, &mut said), Vec::<String>::new());
        let slow = vec![row(1, 60, Some(550)), row(2, 40, None)];
        assert_eq!(
            latency_lines(&s, &slow, &mut said),
            ["latency \"ann\" fair 580 ms"]
        );
        assert_eq!(
            latency_lines(&s, &vec![row(2, 40, None)], &mut said).len(),
            0
        );
        assert_eq!(
            latency_lines(&s, &slow, &mut said),
            ["latency \"ann\" fair 580 ms"]
        );
        let own = vec![row(1, 60, Some(550)), row(2, 40, Some(200))];
        assert_eq!(
            latency_lines(&s, &own, &mut said),
            ["latency \"bo\\u{1b}\" good 220 ms"]
        );
        // Within `HOLD_MS` past an edge, a figure keeps its level and prints nothing.
        let ann = |own_ms| vec![row(1, 60, Some(own_ms)), row(2, 40, Some(200))];
        assert_eq!(
            latency_lines(&s, &ann(590), &mut said),
            Vec::<String>::new()
        );
        assert_eq!(
            latency_lines(&s, &ann(620), &mut said),
            ["latency \"ann\" poor 650 ms"]
        );
        assert_eq!(
            latency_lines(&s, &ann(560), &mut said),
            Vec::<String>::new()
        );
        assert_eq!(
            latency_lines(&s, &ann(500), &mut said),
            ["latency \"ann\" fair 530 ms"]
        );
    }

    #[test]
    fn join_tells_the_room_its_saucer_and_saucer_look() {
        let common = |argv: &[&str]| match Cli::try_parse_from(argv).unwrap().cmd {
            Cmd::Join { common, .. } => common,
            _ => panic!("not a join"),
        };
        let avatar = Avatar::default();
        let worn = common(&[
            "mosh",
            "join",
            "-",
            "--saucer=pod,cherry,cyan,amber,flames",
            "--saucer-look=9,5,3,4,6,5,6,100,204,195,150,200,33",
        ]);
        let sent = looks_of(&worn);
        assert_eq!(&sent.as_bytes()[1..6], &[3, 6, 1, 3, 3]);
        assert_eq!(sent.saucer(&avatar), worn.saucer.unwrap());
        assert_eq!(sent.saucer_look(&avatar), worn.saucer_look.unwrap());
        // A #153 saucer alone is flown as its `from_old`, and says nothing in bytes 25 to 37.
        let old = common(&["mosh", "join", "-", "--saucer=pod,cherry,cyan,amber,flames"]);
        let sent = looks_of(&old);
        assert_eq!(
            sent.saucer_look(&avatar),
            SaucerLook::from_old(old.saucer.unwrap())
        );
        assert!(sent.as_bytes()[25..].iter().take(13).all(|&b| b == 255));
        // Neither: the saucer of the alien, as before.
        let plain = looks_of(&common(&["mosh", "join", "-"]));
        assert_eq!(plain.saucer(&avatar), Saucer::from_alien(&avatar));
        assert_eq!(
            plain.saucer_look(&avatar),
            SaucerLook::from_old(Saucer::from_alien(&avatar))
        );
        assert!(plain.as_bytes()[1..6].iter().all(|&b| b == 255));
    }

    #[test]
    fn saucers_line_lists_each_members_thirteen_bytes() {
        let s = RoomState {
            members: [(
                MemberIdx(0),
                Member {
                    peer: PeerId([0; 32]),
                    name: "a\x1b]0;x\x07".into(),
                    sources: Default::default(),
                    vote: None,
                    joined: 0,
                    addr: Default::default(),
                    away_until: None,
                    avatar: Default::default(),
                    loves_current: false,
                    listen_only: false,
                    verified: false,
                    loves_seat: None,
                    legacy_queue: false,
                },
            )]
            .into(),
            ..Default::default()
        };
        let none = describe_saucers(&s, &Default::default());
        assert!(!none.contains(['\x1b', '\x07']), "{none:?}");
        assert!(none.starts_with("saucers: \""), "{none:?}");
        assert!(
            none.ends_with("=0,0,0,0,0,0,0,203,201,200,200,200,200"),
            "{none:?}"
        );
        let worn = SaucerLook::strict(&[9, 5, 3, 4, 6, 5, 6, 100, 204, 195, 150, 200, 33]).unwrap();
        let table = [(MemberIdx(0), Looks::default().with_saucer_look(&worn))].into();
        let line = describe_saucers(&s, &table);
        assert!(
            line.ends_with("=9,5,3,4,6,5,6,100,204,195,150,200,33"),
            "{line:?}"
        );
    }

    #[test]
    fn peer_names_cannot_drive_the_terminal() {
        // Sets the terminal title, then clears the screen.
        let name = "\x1b]0;pwned\x07\x1b[2J";
        let s = RoomState {
            members: [(
                MemberIdx(0),
                Member {
                    peer: PeerId([0; 32]),
                    name: name.into(),
                    sources: Default::default(),
                    vote: None,
                    joined: 0,
                    addr: Default::default(),
                    away_until: None,
                    avatar: Default::default(),
                    loves_current: false,
                    listen_only: false,
                    verified: false,
                    loves_seat: None,
                    legacy_queue: false,
                },
            )]
            .into(),
            stage: vec![Seat::new(StreamKey {
                member: MemberIdx(0),
                source: SourceId(0),
            })],
            ..Default::default()
        };
        let line = describe(&s);
        assert!(!line.contains(['\x1b', '\x07']), "{line:?}");
        assert!(line.contains("pwned"), "{line:?}");
        let aliens = describe_aliens(&s);
        assert!(!aliens.contains(['\x1b', '\x07']), "{aliens:?}");
        let looks = describe_looks(&s, &Default::default());
        assert!(!looks.contains(['\x1b', '\x07']), "{looks:?}");
        assert!(
            looks.ends_with("=0,1,1,0,1,0,0,0,0,0,0,200,200,200,200,200,200,200,200"),
            "{looks:?}"
        );
        let mut worn = mosh_core::look::Look::from_old(Avatar::default()).bytes();
        worn[0] = 9;
        let worn = mosh_core::look::Look::strict(&worn).unwrap();
        let table = [(
            MemberIdx(0),
            Looks::new(
                mosh_core::mark::StageMark::default(),
                None,
                Temperament::default(),
                Tint::default(),
                mosh_core::looks::Laser::default(),
            )
            .with_alien(&worn),
        )]
        .into();
        let looks = describe_looks(&s, &table);
        assert!(
            looks.ends_with("=9,1,1,0,1,0,0,0,0,0,0,200,200,200,200,200,200,200,200"),
            "{looks:?}"
        );
        assert!(
            aliens.ends_with("=round/two/googly/smile/antennae/plain/lime/night"),
            "{aliens:?}"
        );
        assert_eq!(describe_fans(&s), "fans: none");
        let mut s = s;
        s.members.get_mut(&MemberIdx(0)).unwrap().loves_current = true;
        let fans = describe_fans(&s);
        assert!(
            fans.starts_with("fans: \"") && fans.contains("pwned"),
            "{fans:?}"
        );
        assert!(!fans.contains(['\x1b', '\x07']), "{fans:?}");
        // No looks: the ring. Looks from a newer build with a mark past the list: the ring too.
        let marks = describe_marks(&s, &LooksTable::new());
        assert!(!marks.contains(['\x1b', '\x07']), "{marks:?}");
        assert!(
            marks.starts_with("marks: \"") && marks.ends_with("\"=ring"),
            "{marks:?}"
        );
        let mut looks = LooksTable::new();
        looks.insert(MemberIdx(0), Looks::from_bytes(vec![200, 1]).unwrap());
        assert!(describe_marks(&s, &looks).ends_with("\"=ring"));
        let hat = Looks::new(
            mosh_core::mark::StageMark::PartyHat,
            None,
            Default::default(),
            Default::default(),
            Default::default(),
        );
        looks.insert(MemberIdx(0), hat);
        assert!(describe_marks(&s, &looks).ends_with("\"=partyHat"));
    }

    #[test]
    fn multi_prints_each_seat_with_its_level_and_who_set_it() {
        let mut s = RoomState::default();
        for (i, name) in ["ada", "bo"].into_iter().enumerate() {
            mosh_core::room::join(
                &mut s,
                PeerId([i as u8 + 1; 32]),
                name.into(),
                Default::default(),
            )
            .unwrap();
        }
        let key = |m| StreamKey {
            member: MemberIdx(m),
            source: SourceId(0),
        };
        s.stage = vec![
            Seat::new(key(0)),
            Seat {
                key: key(1),
                level: 35,
                set_by: Some(MemberIdx(0)),
            },
        ];
        assert!(
            describe(&s).ends_with("stage ada:0,bo:0"),
            "{}",
            describe(&s)
        );
        s.mode = Mode::Multi;
        assert!(
            describe(&s).ends_with(r#"mode Multi, stage ada:0@100%,bo:0@35% by "ada""#),
            "{}",
            describe(&s)
        );
        s.mode_locked = true;
        assert!(
            describe(&s).contains("mode Multi (locked), stage ada:0@100%"),
            "{}",
            describe(&s)
        );
    }

    #[test]
    fn aliens_print_as_the_settings_file_names_them() {
        use mosh_core::avatar::{Skin, Top};
        // serde's camelCase, which the app's settings and `E2E ALIEN` line use.
        assert_eq!(option(Top::PointyEars), "pointyEars");
        assert_eq!(option(Top::RoundEars), "roundEars");
        assert_eq!(option(Skin::Periwinkle), "periwinkle");
    }

    #[test]
    fn a_paused_song_says_so() {
        use mosh_core::playing::{Playing, Shown};
        let key = StreamKey {
            member: MemberIdx(1),
            source: SourceId(0),
        };
        let mut song = Playing {
            title: "Night Drive".into(),
            artist: "Mosh Test".into(),
            art: None,
            paused: true,
        };
        let line =
            |p: &Playing| describe_songs(&Shown::from([(key, std::sync::Arc::new(p.clone()))]));
        assert_eq!(
            line(&song),
            r#"playing on 1:0: "Night Drive" by "Mosh Test" (paused)"#
        );
        song.paused = false;
        assert_eq!(
            line(&song),
            r#"playing on 1:0: "Night Drive" by "Mosh Test""#
        );
    }

    #[test]
    fn a_progress_line_names_the_share_and_where_it_stands() {
        let mut s = RoomState::default();
        mosh_core::room::join(&mut s, PeerId([1; 32]), "ada".into(), Default::default()).unwrap();
        let k = StreamKey {
            member: *s.members.keys().next().unwrap(),
            source: SourceId(1),
        };
        // A name the room refuses, as a hostile host could still send one.
        s.members.get_mut(&k.member).unwrap().name = "ada\x1b[2J".into();
        let p = |at_ms, length_ms, paused| {
            Some(Progress {
                at_ms,
                length_ms,
                paused,
            })
        };
        assert_eq!(
            describe_progress(&s, k, p(72_400, 200_000, false)),
            "progress ada\\u{1b}[2J/1 1:12 of 3:20 playing"
        );
        assert_eq!(
            describe_progress(&s, k, p(3_725_000, 4_000_000, true)),
            "progress ada\\u{1b}[2J/1 1:02:05 of 1:06:40 paused"
        );
        assert_eq!(
            describe_progress(&s, k, None),
            "progress ada\\u{1b}[2J/1 none"
        );
    }

    #[test]
    fn progress_lines_come_only_for_shares_that_changed() {
        use mosh_engine::{Progresses, Timed};
        let key = |source| StreamKey {
            member: MemberIdx(0),
            source: SourceId(source),
        };
        let at = std::time::Instant::now();
        let timed = |at_ms| Timed {
            progress: Progress {
                at_ms,
                length_ms: 200_000,
                paused: true,
            },
            at,
        };
        let told = Progresses::from([(key(1), timed(1_000)), (key(2), timed(2_000))]);
        let now = Progresses::from([(key(1), timed(1_000)), (key(3), timed(3_000))]);
        let news: Vec<_> = progress_news(&told, &now).collect();
        assert_eq!(
            news,
            [(key(3), Some(timed(3_000).progress)), (key(2), None)]
        );
    }

    #[test]
    fn a_peer_close_reason_cannot_drive_the_terminal() {
        let why = "closed by peer: \x1b]0;pwned\x07\x1b[2J";
        let e = anyhow::anyhow!("disconnected: {why}");
        let out = report(&e);
        assert!(!out.contains(['\x1b', '\x07']), "{out:?}");
        assert!(
            out.contains("disconnected") && out.contains("pwned"),
            "{out:?}"
        );
    }
}
