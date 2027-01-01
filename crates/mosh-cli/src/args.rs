//! Command line shape and the spec strings (`tone:440`, `wav:out.wav`, ...).

use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::error::ErrorKind;
use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use mosh_audio::capture::{AppMatch, CaptureTarget, default_exclusions};
use mosh_core::busy::Menu;
use mosh_core::chatter::{Chatter, Feeling, Reaction, Words};
use mosh_core::handoff::Policy;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::look::Look;
use mosh_core::looks::Laser;
use mosh_core::mark::StageMark;
use mosh_core::remote::MediaAction;
use mosh_core::room::{ModeKind, SourceKind};
use mosh_core::saucer::{Dome, Hull, Lights, Paint, Saucer, SaucerLook, Trim};
use mosh_core::turns::{
    MAX_BLOCK_SLOTS, MAX_LONG_SONG_MS, MIN_LONG_SONG_MS, Preset, Slot, TurnRule,
};
use mosh_core::wire::{MAX_SEAT_LEVEL, MAX_SOURCES_PER_MEMBER, MAX_TURN_MS, MIN_TURN_MS};
use mosh_engine::fetch::MediaUrl;
use mosh_engine::{Listen, NUDGE_MS, Output, Relays};

#[derive(Parser, Debug)]
#[command(name = "mosh", about = "Share live audio with friends, headless")]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Cmd,
}

impl Cli {
    /// `Cli::parse` plus the checks clap cannot express, so they fail before anything opens.
    pub fn parse_checked() -> Cli {
        let cli = Cli::parse();
        if let Cmd::Host { common, .. } | Cmd::Join { common, .. } = &cli.cmd
            && let Err((kind, why)) = common.check()
        {
            Cli::command().error(kind, why).exit();
        }
        cli
    }
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Host a room and print the ticket of its one invite on stdout. The invite never asks
    /// first, because a headless host has no one to admit a knock.
    Host {
        #[arg(long, value_parser = parse_mode, default_value = "open")]
        mode: ModeKind,
        /// Host a round robin that follows the song, from the start: `in-turn`, `snake` or
        /// `shuffle`, then `:<each>` (1 to 9 songs a block), `,time:<secs>` (10 to 3600; with
        /// `,cut` the turn ends at the time) and `,long:<minutes>` (5 to 30, the longest song).
        /// Examples: `in-turn`, `snake:2`, `in-turn,time:30,cut`. Not with `--mode`.
        #[arg(long, value_name = "SPEC", value_parser = parse_turns, conflicts_with = "mode")]
        turns: Option<TurnRule>,
        /// Lock the mode once hosting, so only this host changes it. By default any member may.
        #[arg(long)]
        lock_mode: bool,
        /// The invite admits new people for this many minutes, 1 to 10080. By default it lasts
        /// as long as the room.
        #[arg(long, value_name = "MINUTES", value_parser = clap::value_parser!(u64).range(1..=10_080))]
        invite_expires: Option<u64>,
        /// At most this many people, 1 to 16, may join through the invite. By default any
        /// number may.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..=16))]
        invite_uses: Option<u16>,
        /// Let members invite their friends: share with them the code of a second invite, which
        /// everyone knocks on. Its code lasts 15 minutes, and this CLI does not make another.
        #[arg(long)]
        member_invites: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Join a room.
    Join {
        /// A `mosh2...` ticket or an invite link, or `-` to read it from stdin. Other users can
        /// read the arguments of a running process, and the ticket holds the invite.
        ticket: String,
        /// Hold each packet this many ms, 0 to 2000, before it plays, as a slow network would. A
        /// test lever: the room's latency to the host shows it.
        #[arg(long, value_name = "MS", default_value_t = 0, value_parser = clap::value_parser!(u64).range(0..=2_000))]
        hold_ms: u64,
        /// Join as a member that only listens: a host on `audiomosh/31` never picks it to host.
        #[arg(long)]
        listen_only: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Sit in the lobby: answer friends over the friend link, ask each `--friend` every 20 s
    /// and print who answered. A test lever, with a pass this peer signs itself.
    Friends {
        #[command(flatten)]
        friends: crate::friends::FriendArgs,
        /// Secret key file, default <config dir>/audiomosh/identity.key.
        #[arg(long)]
        identity: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = RelayArg::Default)]
        relays: RelayArg,
        /// Seconds to stay, default until Ctrl-C.
        #[arg(long, value_parser = parse_duration)]
        duration: Option<Duration>,
        /// Join the first invite that arrives: a host's on its key, a member's with the code
        /// fetched from that member, knocking if the host says so. Plays nothing.
        #[arg(long)]
        join_invites: bool,
    },
    /// List apps that can be captured.
    Apps,
    /// List input and output devices.
    Devices,
}

#[derive(Args, Debug)]
pub struct Common {
    #[arg(long)]
    pub name: Option<String>,
    /// tone:<hz>, app:<name>, everything or device[:<name>]. Repeatable.
    #[arg(long, value_parser = parse_publish)]
    pub publish: Vec<Publish>,
    /// Show the room what each `app:` and `everything` share's player plays: its title, artist
    /// and art. Off by default.
    #[arg(long)]
    pub show_playing: bool,
    /// Let every member press Next, Previous and Play/Pause on the player of each `app:` and
    /// `everything` share. The host and this member always can. Off by default.
    #[arg(long)]
    pub let_room_press: bool,
    /// What happens to the player of each `app:` and `everything` share while someone else holds
    /// the stage: `off` leaves it alone, `pause` pauses it and plays it again when the share is
    /// back, as the app's "Pause my player" does. There is no `mute`: the CLI keeps no journal to
    /// repair a mute after a crash.
    #[arg(long, value_parser = parse_handoff, default_value = "off")]
    pub handoff: Policy,
    /// While the `app:` share is on stage, hear it when the middle friend does: the app goes silent
    /// at the speakers and AudioMosh plays its own copy late. `--hear-with-room=<ms>`, -100 to
    /// 400, moves it later or earlier. Linux only so far. stderr says when it goes on or off.
    #[arg(
        long,
        value_name = "NUDGE_MS",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "0",
        allow_hyphen_values = true,
        value_parser = clap::value_parser!(i16).range(nudge_range())
    )]
    pub hear_with_room: Option<i16>,
    /// Read commands from stdin, one per line. `next`, `previous` and `play-pause` press that key
    /// on the share on stage, and the room's answer goes to stderr. In a Multi room:
    /// `join-stage [<source>|queue]` takes a seat with this member's own share or queue (by
    /// default its first share, else its queue), `leave-stage [<source>|queue]` frees it
    /// (by default this member's own seat), `seat-level <member> <source> <0-100>` sets any seat's
    /// level for the whole room. In any mode, `stage-level <0-200>`
    /// sets this member's own level for the stage, which no one else hears.
    /// `mode open|elected|queue|multi|rr:<secs>` asks for a mode, and the host's `lock-mode` and
    /// `unlock-mode` say whether only the host may. With `join -`, the ticket's line comes
    /// first.
    #[arg(long)]
    pub keys_from_stdin: bool,
    /// Favorite each song that goes on stage, once, so the host tells its owner, and say so to the
    /// room, so this member's alien dances for it. Saves nothing.
    #[arg(long)]
    pub love: bool,
    /// An audio file, or an http(s) link that this machine downloads first, to add to the room's
    /// queue once joined. Repeatable, played in order. The queue plays when the host runs
    /// `--mode queue`, or in Open mode while your own queue holds the stage (`--play-queue`).
    /// Links to web pages need yt-dlp on PATH.
    #[arg(long, value_name = "FILE|URL", value_parser = parse_queue)]
    pub queue: Vec<QueueItem>,
    /// In Open mode, put your own queue on stage once the host lists your `--queue` tracks, so
    /// they play now, in order. The stage is left free for anyone when they run out.
    #[arg(long, requires = "queue")]
    pub play_queue: bool,
    /// In Elected mode, vote once joined: `queue` for your own queue, once the host lists your
    /// `--queue` tracks, or `<member>:<source>` for that stream. The host refuses a vote for a
    /// stream that cannot win, such as one nobody shares.
    #[arg(long, value_parser = parse_vote)]
    pub vote: Option<VoteFor>,
    /// stage, solo:<member>:<source> or mix.
    #[arg(long, value_parser = parse_listen, default_value = "stage")]
    pub listen: Listen,
    /// device, device:<name>, wav:<path> or none.
    #[arg(long, value_parser = parse_output, default_value = "device")]
    pub output: OutputSpec,
    /// Seconds to stay, default until Ctrl-C.
    #[arg(long, value_parser = parse_duration)]
    pub duration: Option<Duration>,
    /// Secret key file, default <config dir>/audiomosh/identity.key, or join.key for `join`.
    #[arg(long)]
    pub identity: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = RelayArg::Default)]
    pub relays: RelayArg,
    #[command(flatten)]
    pub friends: crate::friends::FriendArgs,
    /// Invite this friend once they answer from the room: as its host, or on a guest with the
    /// host's member code once it is here.
    #[arg(long, value_name = "ID", requires = "pass_service")]
    pub invite_friend: Option<u64>,
    /// How often this member's alien speaks on its own: off, rare or lively. Off by default, so
    /// a headless peer keeps quiet unless asked.
    #[arg(long, value_parser = parse_chatter, default_value = "off")]
    pub chatter: Chatter,
    /// Every choice the alien makes draws this instead of a random value: 0 always quips and
    /// always answers. For tests.
    #[arg(long, hide = true)]
    pub chatter_roll: Option<u32>,
    /// Words for this member's alien to say once joined, as `--say="hello there"`: 1 to 40
    /// characters on one line. Repeatable, 5 s apart, as the host allows. The `=` is required, so
    /// a line may start with `-` and a missing one never swallows the next argument, which clap
    /// would echo, ticket and all. Checked by `parse_says`, not by clap, so a refused line is
    /// never echoed into a terminal log.
    #[arg(
        long,
        value_name = "TEXT",
        require_equals = true,
        allow_hyphen_values = true
    )]
    pub say: Vec<String>,
    /// The alien this member wears in the room, as its look's 19 bytes: `--look=9,1,1,0,…` (see
    /// `mosh_core::look`). Peers on 0.4.0 still see the default alien. Without it, the room draws
    /// the default alien.
    #[arg(long, value_name = "BYTES", require_equals = true, value_parser = parse_look)]
    pub look: Option<Look>,
    /// The #153 saucer this member flies, by its option names: `--saucer=pod,cherry,cyan,amber,flames`
    /// is hull, paint, lights, dome and trim, in bytes 1 to 5. Builds before the saucer look fly
    /// it. Without it, the room flies the saucer of the member's alien.
    #[arg(long, value_name = "NAMES", require_equals = true, value_parser = parse_saucer)]
    pub saucer: Option<Saucer>,
    /// The saucer with every part, as its look's 13 bytes: `--saucer-look=9,5,3,4,6,5,6,100,204,…`
    /// (see `mosh_core::saucer`), in bytes 25 to 37. Refused unless every byte names an option.
    /// Without it, the room flies `--saucer`, or the saucer of the member's alien.
    #[arg(long, value_name = "BYTES", require_equals = true, value_parser = parse_saucer_look)]
    pub saucer_look: Option<SaucerLook>,
    /// The feeling every `--say` goes out in: plain, excited, chill, smug, confused, wholesome or
    /// weird. As `--feel=confused`, with the `=`, so a missing name never swallows the next
    /// argument, which clap would echo. Checked by `parse_feel`, which names this flag and never
    /// the text it was given.
    #[arg(long, value_name = "NAME", require_equals = true)]
    pub feel: Option<String>,
    /// A reaction to pop over this member's alien once joined: alien, ufo, planet, comet,
    /// galaxy, invader, telescope, potion, tractorBeam, flyby, headbang, dizzy or hype. Repeatable.
    /// The last three reach only members on `audiomosh/28` or newer.
    #[arg(long, value_name = "NAME", value_parser = parse_reaction)]
    pub react: Vec<Reaction>,
    /// The mark this member's alien wears while it is on stage: ring, star, eq, pulse, beam,
    /// moon, signal, stars, nebula, plasma, dust, partyHat, shades, cowFan or stache. The ring
    /// by default.
    #[arg(long, value_name = "NAME", value_parser = parse_mark)]
    pub mark: Option<StageMark>,
    /// Tell the room this member works in a menu once joined, as the app does while one is
    /// open: other, settings, library, share, invite, sequencer, temperament or favorites.
    #[arg(long, value_name = "NAME", value_parser = parse_menu)]
    pub menu: Option<Menu>,
    /// How this member's laser looks to the room, as the bytes of its type and impact in the
    /// app's order: `4,3` is a comet that sparkles. 0,0 (a bolt that leaves soot) by default.
    #[arg(long, value_name = "TYPE,IMPACT", value_parser = parse_laser, default_value = "0,0")]
    pub laser: Laser,
}

impl Common {
    fn check(&self) -> Result<(), (ErrorKind, String)> {
        if self.publish.len() > MAX_SOURCES_PER_MEMBER {
            return Err((
                ErrorKind::TooManyValues,
                format!("--publish may be given at most {MAX_SOURCES_PER_MEMBER} times"),
            ));
        }
        let app = |p: &Publish| matches!(p, Publish::App(_));
        if self.hear_with_room.is_some()
            && (self.publish.is_empty() || !self.publish.iter().all(app))
        {
            return Err((
                ErrorKind::ArgumentConflict,
                "--hear-with-room needs --publish app:<name> and no other kind of share: only an \
                 app can be silenced at the speakers while the room still hears it"
                    .into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum RelayArg {
    Default,
    Disabled,
}

impl From<RelayArg> for Relays {
    fn from(r: RelayArg) -> Relays {
        match r {
            RelayArg::Default => Relays::Default,
            RelayArg::Disabled => Relays::Disabled,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Publish {
    Tone(f32),
    App(String),
    Everything,
    Device(Option<String>),
}

impl Publish {
    pub fn label(&self) -> String {
        match self {
            Publish::Tone(hz) => format!("tone {hz} Hz"),
            Publish::App(a) => a.clone(),
            Publish::Everything => "everything".into(),
            Publish::Device(d) => d.clone().unwrap_or_else(|| "input device".into()),
        }
    }

    pub fn kind(&self) -> SourceKind {
        match self {
            Publish::Tone(_) | Publish::App(_) => SourceKind::Apps,
            Publish::Everything => SourceKind::System,
            Publish::Device(_) => SourceKind::Device,
        }
    }

    pub fn target(&self) -> Option<CaptureTarget> {
        Some(match self {
            Publish::Tone(_) => return None,
            Publish::App(a) => {
                CaptureTarget::Apps(vec![AppMatch::Binary(a.clone()), AppMatch::Name(a.clone())])
            }
            Publish::Everything => CaptureTarget::EverythingExcept(default_exclusions()),
            Publish::Device(d) => CaptureTarget::Device(d.clone()),
        })
    }
}

/// `--output` as parsed. `Output` itself has no `PartialEq`.
#[derive(Clone, Debug, PartialEq)]
pub enum OutputSpec {
    Device(Option<String>),
    Wav(PathBuf),
    None,
}

impl From<OutputSpec> for Output {
    fn from(o: OutputSpec) -> Output {
        match o {
            OutputSpec::Device(d) => Output::Device(d),
            OutputSpec::Wav(p) => Output::Wav(p),
            OutputSpec::None => Output::None,
        }
    }
}

fn nudge_range() -> std::ops::RangeInclusive<i64> {
    i64::from(*NUDGE_MS.start())..=i64::from(*NUDGE_MS.end())
}

fn nonempty(what: &str, s: &str) -> Result<String> {
    if s.is_empty() {
        bail!("{what} is empty");
    }
    Ok(s.to_owned())
}

pub fn parse_chatter(s: &str) -> Result<Chatter> {
    Ok(match s {
        "off" => Chatter::Off,
        "rare" => Chatter::Rare,
        "lively" => Chatter::Lively,
        _ => bail!("expected off, rare or lively"),
    })
}

pub fn parse_handoff(s: &str) -> Result<Policy> {
    Ok(match s {
        "off" => Policy::Off,
        "pause" => Policy::Pause,
        _ => bail!("expected off or pause"),
    })
}

pub fn parse_look(s: &str) -> Result<Look> {
    let bytes: Vec<u8> = s
        .split(',')
        .map(|n| n.trim().parse())
        .collect::<Result<_, _>>()
        .context("expected 19 numbers from 0 to 255, split by commas")?;
    Look::strict(&bytes).context("expected 19 numbers, each an option of its part")
}

pub fn parse_saucer(s: &str) -> Result<Saucer> {
    let names: Vec<&str> = s.split(',').map(str::trim).collect();
    let [hull, paint, lights, dome, trim] = names[..] else {
        bail!("expected 5 names: hull,paint,lights,dome,trim");
    };
    Ok(Saucer {
        hull: Hull::from_name(hull).context("hull is not one of the saucer's options")?,
        paint: Paint::from_name(paint).context("paint is not one of the saucer's options")?,
        lights: Lights::from_name(lights).context("lights is not one of the saucer's options")?,
        dome: Dome::from_name(dome).context("dome is not one of the saucer's options")?,
        trim: Trim::from_name(trim).context("trim is not one of the saucer's options")?,
    })
}

pub fn parse_saucer_look(s: &str) -> Result<SaucerLook> {
    let bytes: Vec<u8> = s
        .split(',')
        .map(|n| n.trim().parse())
        .collect::<Result<_, _>>()
        .context("expected 13 numbers from 0 to 255, split by commas")?;
    SaucerLook::strict(&bytes).context("expected 13 numbers, each an option of its part")
}

pub fn parse_words(s: &str) -> Result<Words> {
    Words::new(s).context("say 1 to 40 characters on one line")
}

/// Every `--say`, as words, or which one is refused, by its place: never its text.
pub fn parse_says(says: &[String]) -> Result<Vec<Words>> {
    says.iter()
        .enumerate()
        .map(|(i, s)| parse_words(s).with_context(|| format!("--say number {}", i + 1)))
        .collect()
}

/// The feeling `--feel` names, plain when it is not given. An unknown name is refused by the
/// flag, never echoed.
pub fn parse_feel(feel: Option<&str>) -> Result<Feeling> {
    let Some(name) = feel else {
        return Ok(Feeling::Plain);
    };
    Feeling::named(name).with_context(|| {
        let names: Vec<&str> = Feeling::ALL.iter().map(|f| f.name()).collect();
        format!("--feel: expected one of {}", names.join(", "))
    })
}

pub fn parse_mark(s: &str) -> Result<StageMark> {
    StageMark::from_name(s).with_context(|| {
        let names: Vec<&str> = StageMark::ALL.iter().map(|m| m.name()).collect();
        format!("expected one of {}", names.join(", "))
    })
}

pub fn parse_reaction(s: &str) -> Result<Reaction> {
    Reaction::named(s).with_context(|| {
        let names: Vec<&str> = Reaction::ALL.iter().map(|r| r.name()).collect();
        format!("expected one of {}", names.join(", "))
    })
}

pub fn parse_menu(s: &str) -> Result<Menu> {
    Menu::from_name(s).with_context(|| {
        let names: Vec<&str> = Menu::ALL.iter().map(|m| m.name()).collect();
        format!("expected one of {}", names.join(", "))
    })
}

pub fn parse_laser(s: &str) -> Result<Laser> {
    let (kind, impact) = s
        .split_once(',')
        .and_then(|(k, i)| Some((k.parse().ok()?, i.parse().ok()?)))
        .context("expected two bytes, such as 4,3")?;
    Ok(Laser { kind, impact })
}

pub fn parse_mode(s: &str) -> Result<ModeKind> {
    Ok(match s.split_once(':') {
        None if s == "open" => ModeKind::Open,
        None if s == "elected" => ModeKind::Elected,
        None if s == "queue" => ModeKind::Queue,
        None if s == "multi" => ModeKind::Multi,
        Some(("rr", secs)) => {
            let secs: u64 = secs.parse().context("rr:<secs> needs whole seconds")?;
            let ms = secs.saturating_mul(1000);
            if !(MIN_TURN_MS..=MAX_TURN_MS).contains(&ms) {
                bail!(
                    "turn length must be {} to {} seconds",
                    MIN_TURN_MS / 1000,
                    MAX_TURN_MS / 1000
                );
            }
            ModeKind::RoundRobin { turn_ms: ms }
        }
        _ => bail!("mode is open, elected, queue, multi or rr:<secs>"),
    })
}

pub fn parse_turns(s: &str) -> Result<TurnRule> {
    let mut parts = s.split(',');
    let head = parts.next().unwrap_or_default();
    let (kind, each) = match head.split_once(':') {
        Some((kind, each)) => (kind, Some(each)),
        None => (head, None),
    };
    let (preset, shuffle) = match kind {
        "in-turn" => (Preset::InTurn, false),
        "snake" => (Preset::Snake, false),
        "shuffle" => (Preset::InTurn, true),
        _ => bail!("turns start with in-turn, snake or shuffle"),
    };
    let each = match each {
        None => 1,
        Some(n) => match n.parse::<u8>() {
            Ok(n) if (1..=MAX_BLOCK_SLOTS).contains(&n) => n,
            _ => bail!("songs per turn must be 1 to {MAX_BLOCK_SLOTS}"),
        },
    };
    let (mut time, mut cut, mut long) = (None, false, None);
    for part in parts {
        match part.split_once(':') {
            Some(("time", secs)) if time.is_none() => {
                let ms = secs
                    .parse::<u64>()
                    .ok()
                    .and_then(|s| s.checked_mul(1000))
                    .filter(|ms| (MIN_TURN_MS..=MAX_TURN_MS).contains(ms));
                time = Some(ms.with_context(|| {
                    format!(
                        "time must be {} to {} seconds",
                        MIN_TURN_MS / 1000,
                        MAX_TURN_MS / 1000
                    )
                })?);
            }
            Some(("long", minutes)) if long.is_none() => {
                let ms = minutes
                    .parse::<u32>()
                    .ok()
                    .and_then(|m| m.checked_mul(60_000))
                    .filter(|ms| (MIN_LONG_SONG_MS..=MAX_LONG_SONG_MS).contains(ms));
                long = Some(ms.with_context(|| {
                    format!(
                        "long must be {} to {} minutes",
                        MIN_LONG_SONG_MS / 60_000,
                        MAX_LONG_SONG_MS / 60_000
                    )
                })?);
            }
            None if part == "cut" && !cut => cut = true,
            _ => bail!("expected time:<secs>, cut or long:<minutes>, once each, got {part:?}"),
        }
    }
    let slot = match (time, cut) {
        (Some(ms), cut) => Slot::Time { ms, cut },
        (None, false) => Slot::Song,
        (None, true) => bail!("cut needs time:<secs>"),
    };
    let long_song_ms = long.unwrap_or(mosh_core::turns::DEFAULT_LONG_SONG_MS);
    Ok(TurnRule::following(
        preset,
        each,
        shuffle,
        slot,
        long_song_ms,
    ))
}

/// Something to queue: a file on this machine, or a link only this machine fetches.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueItem {
    File(PathBuf),
    Link(MediaUrl),
}

pub fn parse_queue(s: &str) -> Result<QueueItem> {
    let scheme = s
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    match scheme.as_deref() {
        None => Ok(QueueItem::File(PathBuf::from(s))),
        Some("http" | "https") => Ok(QueueItem::Link(MediaUrl::parse(s)?)),
        Some(_) => bail!("only http and https links can be queued"),
    }
}

pub fn parse_publish(s: &str) -> Result<Publish> {
    Ok(match s.split_once(':') {
        None if s == "everything" => Publish::Everything,
        None if s == "device" => Publish::Device(None),
        Some(("device", n)) => Publish::Device(Some(nonempty("device name", n)?)),
        Some(("app", n)) => Publish::App(nonempty("app name", n)?),
        Some(("tone", hz)) => {
            let hz = f32::from_str(hz).context("tone:<hz> needs a number")?;
            if !(1.0..=21_845.0).contains(&hz) {
                bail!("tone must be 1 to 21845 Hz");
            }
            Publish::Tone(hz)
        }
        _ => bail!("publish is tone:<hz>, app:<name>, everything or device[:<name>]"),
    })
}

pub fn parse_duration(s: &str) -> Result<Duration> {
    let secs = f64::from_str(s).context("duration is a number of seconds")?;
    Duration::try_from_secs_f64(secs)
        .map_err(|_| anyhow::anyhow!("duration must be 0 to 1.8e19 seconds"))
}

pub fn parse_listen(s: &str) -> Result<Listen> {
    Ok(match s.split(':').collect::<Vec<_>>()[..] {
        ["stage"] => Listen::Stage,
        ["mix"] => Listen::Mix,
        ["solo", member, source] => Listen::Solo(StreamKey {
            member: MemberIdx(member.parse().context("solo member is a number 0 to 255")?),
            source: SourceId(source.parse().context("solo source is a number 0 to 255")?),
        }),
        _ => bail!("listen is stage, solo:<member>:<source> or mix"),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoteFor {
    OwnQueue,
    Stream(StreamKey),
}

pub fn parse_vote(s: &str) -> Result<VoteFor> {
    Ok(match s.split(':').collect::<Vec<_>>()[..] {
        ["queue"] => VoteFor::OwnQueue,
        [member, source] => VoteFor::Stream(StreamKey {
            member: MemberIdx(member.parse().context("vote member is a number 0 to 255")?),
            source: SourceId(source.parse().context("vote source is a number 0 to 255")?),
        }),
        _ => bail!("vote is queue or <member>:<source>"),
    })
}

/// A key from `--keys-from-stdin`: next, previous or play-pause.
pub fn parse_key(s: &str) -> Result<MediaAction> {
    Ok(match s.trim() {
        "next" => MediaAction::Next,
        "previous" => MediaAction::Previous,
        "play-pause" => MediaAction::PlayPause,
        _ => bail!("a key is next, previous or play-pause"),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Press(MediaAction),
    JoinStage(Option<SourceId>),
    LeaveStage(Option<SourceId>),
    SeatLevel { key: StreamKey, level: u8 },
    StageLevel { gain: f32 },
    Mode(ModeKind),
    LockMode(bool),
}

fn parse_source(s: &str) -> Result<SourceId> {
    if s == "queue" {
        return Ok(SourceId::QUEUE);
    }
    Ok(SourceId(
        s.parse()
            .context("a source is a number 0 to 255 or queue")?,
    ))
}

fn parse_percent(s: &str, max: u8) -> Result<u8> {
    let n: u8 = s
        .strip_suffix('%')
        .unwrap_or(s)
        .parse()
        .ok()
        .filter(|n| *n <= max)
        .with_context(|| format!("a level is a whole number 0 to {max}"))?;
    Ok(n)
}

pub fn parse_command(line: &str) -> Result<Command> {
    let words: Vec<&str> = line.split_whitespace().collect();
    Ok(match words[..] {
        ["join-stage"] => Command::JoinStage(None),
        ["join-stage", source] => Command::JoinStage(Some(parse_source(source)?)),
        ["leave-stage"] => Command::LeaveStage(None),
        ["leave-stage", source] => Command::LeaveStage(Some(parse_source(source)?)),
        ["seat-level", member, source, level] => Command::SeatLevel {
            key: StreamKey {
                member: MemberIdx(member.parse().context("a member is a number 0 to 255")?),
                source: parse_source(source)?,
            },
            level: parse_percent(level, MAX_SEAT_LEVEL)?,
        },
        ["stage-level", level] => Command::StageLevel {
            gain: f32::from(parse_percent(level, 200)?) / 100.0,
        },
        ["mode", mode] => Command::Mode(parse_mode(mode)?),
        ["lock-mode"] => Command::LockMode(true),
        ["unlock-mode"] => Command::LockMode(false),
        _ => match parse_key(line) {
            Ok(key) => Command::Press(key),
            Err(_) => bail!(
                "a command is next, previous, play-pause, join-stage [<source>|queue], \
                 leave-stage [<source>|queue], seat-level <member> <source> <0-100>, \
                 stage-level <0-200>, mode open|elected|queue|multi|rr:<secs>, lock-mode or \
                 unlock-mode"
            ),
        },
    })
}

pub fn parse_output(s: &str) -> Result<OutputSpec> {
    Ok(match s.split_once(':') {
        None if s == "device" => OutputSpec::Device(None),
        None if s == "none" => OutputSpec::None,
        Some(("device", n)) => OutputSpec::Device(Some(nonempty("device name", n)?)),
        Some(("wav", p)) => OutputSpec::Wav(nonempty("wav path", p)?.into()),
        _ => bail!("output is device, device:<name>, wav:<path> or none"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_items_are_files_or_web_links() {
        assert_eq!(
            parse_queue("song.wav").unwrap(),
            QueueItem::File(PathBuf::from("song.wav"))
        );
        let QueueItem::Link(url) = parse_queue("HTTPS://example.com/a.mp3?sig=x").unwrap() else {
            panic!()
        };
        assert_eq!(url.redacted(), "https://example.com/a.mp3");
        for bad in ["file:///etc/passwd", "ftp://example.com/a.mp3", "https://"] {
            assert!(parse_queue(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn marks_by_name() {
        assert_eq!(parse_mark("partyHat").unwrap(), StageMark::PartyHat);
        assert_eq!(parse_mark("ring").unwrap(), StageMark::Ring);
        assert!(parse_mark("PartyHat").is_err());
        assert!(parse_mark("fez").is_err());
        let cli = Cli::try_parse_from(["mosh", "join", "-", "--mark", "cowFan"]);
        let Cmd::Join { common, .. } = cli.unwrap().cmd else {
            panic!("not a join")
        };
        assert_eq!(common.mark, Some(StageMark::CowFan));
    }

    #[test]
    fn keys() {
        assert_eq!(parse_key("next").unwrap(), MediaAction::Next);
        assert_eq!(parse_key(" previous\n").unwrap(), MediaAction::Previous);
        assert_eq!(parse_key("play-pause").unwrap(), MediaAction::PlayPause);
        for bad in ["", "Next", "stop", "next next"] {
            assert!(parse_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn stage_commands() {
        let at = |m, s| StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        };
        for (line, want) in [
            ("next", Command::Press(MediaAction::Next)),
            ("join-stage", Command::JoinStage(None)),
            ("join-stage 2", Command::JoinStage(Some(SourceId(2)))),
            (
                "join-stage queue",
                Command::JoinStage(Some(SourceId::QUEUE)),
            ),
            ("leave-stage", Command::LeaveStage(None)),
            ("leave-stage 0", Command::LeaveStage(Some(SourceId(0)))),
            (
                "seat-level 3 1 40",
                Command::SeatLevel {
                    key: at(3, 1),
                    level: 40,
                },
            ),
            (
                " seat-level 0 queue 100% ",
                Command::SeatLevel {
                    key: at(0, 255),
                    level: 100,
                },
            ),
            ("stage-level 150", Command::StageLevel { gain: 1.5 }),
            ("stage-level 0", Command::StageLevel { gain: 0.0 }),
            ("mode queue", Command::Mode(ModeKind::Queue)),
            (
                "mode rr:20",
                Command::Mode(ModeKind::RoundRobin { turn_ms: 20_000 }),
            ),
            ("lock-mode", Command::LockMode(true)),
            ("unlock-mode", Command::LockMode(false)),
        ] {
            assert_eq!(parse_command(line).unwrap(), want, "{line}");
        }
        for bad in [
            "",
            "join-stage a",
            "join-stage 1 2",
            "seat-level 3 1",
            "seat-level 3 1 101",
            "seat-level 300 1 5",
            "seat-level 3 1 -5",
            "stage-level 201",
            "stage-level",
            "leave",
            "mode",
            "mode disco",
            "mode rr:1",
            "lock-mode now",
        ] {
            assert!(parse_command(bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse_mode("multi").unwrap(), ModeKind::Multi);
    }

    #[test]
    fn join_holds_packets_for_up_to_two_seconds() {
        let hold = |extra: &[&str]| {
            let mut argv = vec!["mosh", "join", "-"];
            argv.extend(extra);
            match Cli::try_parse_from(argv).map(|c| c.cmd) {
                Ok(Cmd::Join { hold_ms, .. }) => Some(hold_ms),
                _ => None,
            }
        };
        assert_eq!(hold(&[]), Some(0));
        assert_eq!(hold(&["--hold-ms", "600"]), Some(600));
        assert_eq!(hold(&["--hold-ms=2000"]), Some(2_000));
        assert_eq!(hold(&["--hold-ms", "2001"]), None);
        assert_eq!(hold(&["--hold-ms", "-1"]), None);
        assert!(Cli::try_parse_from(["mosh", "host", "--hold-ms", "5"]).is_err());
    }

    #[test]
    fn hear_with_room_takes_a_nudge_and_only_app_shares() {
        let host = |args: &[&str]| {
            let all = ["mosh", "host"].iter().chain(args);
            match Cli::try_parse_from(all).map(|c| c.cmd) {
                Ok(Cmd::Host { common, .. }) => Ok(common),
                Ok(_) => panic!("not a host"),
                Err(e) => Err(e.to_string()),
            }
        };
        let app = ["--publish", "app:mpv"];
        let nudge = |flag| host(&[app[0], app[1], flag]).map(|c| c.hear_with_room);
        assert_eq!(host(&app).unwrap().hear_with_room, None);
        assert_eq!(nudge("--hear-with-room").unwrap(), Some(0));
        assert_eq!(nudge("--hear-with-room=-100").unwrap(), Some(-100));
        assert_eq!(nudge("--hear-with-room=400").unwrap(), Some(400));
        for bad in [
            "--hear-with-room=-101",
            "--hear-with-room=401",
            "--hear-with-room=x",
            "--hear-with-room=",
        ] {
            assert!(nudge(bad).is_err(), "{bad}");
        }
        let check = |args: &[&str]| host(args).unwrap().check();
        assert!(check(&[app[0], app[1], "--hear-with-room"]).is_ok());
        assert!(check(&["--publish", "tone:440"]).is_ok());
        for others in [
            &["--hear-with-room"][..],
            &["--hear-with-room", "--publish", "everything"],
            &["--hear-with-room", "--publish", "tone:440"],
            &["--hear-with-room", app[0], app[1], "--publish", "device"],
        ] {
            let (_, why) = check(others).unwrap_err();
            assert!(why.contains("only an app can be silenced"), "{why}");
        }
    }

    #[test]
    fn a_menu_by_its_name() {
        assert_eq!(parse_menu("library").unwrap(), Menu::Library);
        let e = parse_menu("Library").unwrap_err().to_string();
        assert!(e.contains("settings, library"), "{e}");
        let cli = Cli::try_parse_from(["mosh", "join", "-", "--menu", "settings"]).unwrap();
        let Cmd::Join { common, .. } = cli.cmd else {
            panic!("not a join")
        };
        assert_eq!(common.menu, Some(Menu::Settings));
        assert_eq!(common.laser, Laser::default());
    }

    #[test]
    fn a_saucer_by_its_names_and_a_saucer_look_by_its_bytes() {
        let want = Saucer {
            hull: Hull::Pod,
            paint: Paint::Cherry,
            lights: Lights::Cyan,
            dome: Dome::Amber,
            trim: Trim::Flames,
        };
        assert_eq!(parse_saucer("pod,cherry,cyan,amber,flames").unwrap(), want);
        assert_eq!(
            parse_saucer(" pod , cherry,cyan,amber, flames").unwrap(),
            want
        );
        for bad in [
            "",
            "pod",
            "pod,cherry,cyan,amber",
            "pod,cherry,cyan,amber,flames,x",
            "Pod,cherry,cyan,amber,flames",
            "pod,cherry,cyan,amber,lasers",
            "cherry,pod,cyan,amber,flames",
            "0,0,0,0,0",
        ] {
            assert!(parse_saucer(bad).is_err(), "{bad:?}");
        }
        let worn = "9,5,3,4,6,5,6,100,204,195,150,200,33";
        assert_eq!(
            parse_saucer_look(worn)
                .unwrap()
                .bytes()
                .map(|b| b.to_string())
                .join(","),
            worn
        );
        for bad in [
            "",
            "1,2,3",
            "a",
            "10,5,3,4,6,5,6,100,204,195,150,200,33",
            "9,5,3,4,6,5,6,100,206,195,150,200,33",
            "9,5,3,4,6,5,6,100,204,195,150,200,33,0",
            "9,5,3,4,6,5,6,100,204,195,150,200,255",
        ] {
            assert!(parse_saucer_look(bad).is_err(), "{bad:?}");
        }
        let cli = Cli::try_parse_from([
            "mosh",
            "join",
            "-",
            "--saucer=pod,cherry,cyan,amber,flames",
            &format!("--saucer-look={worn}"),
        ]);
        let Cmd::Join { common, .. } = cli.unwrap().cmd else {
            panic!("not a join")
        };
        assert_eq!(common.saucer, Some(want));
        assert_eq!(common.saucer_look, Some(parse_saucer_look(worn).unwrap()));
        // Like `--look=`, the value follows an `=`, and none is given by default.
        assert!(
            Cli::try_parse_from([
                "mosh",
                "join",
                "-",
                "--saucer",
                "pod,cherry,cyan,amber,flames"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["mosh", "join", "-", "--saucer-look=1,2"]).is_err());
        let Cmd::Join { common, .. } = Cli::try_parse_from(["mosh", "join", "-"]).unwrap().cmd
        else {
            panic!("not a join")
        };
        assert_eq!((common.saucer, common.saucer_look), (None, None));
    }

    #[test]
    fn a_laser_by_its_bytes() {
        let laser = Laser { kind: 4, impact: 3 };
        assert_eq!(parse_laser("4,3").unwrap(), laser);
        for bad in ["4", "4,", "4,3,1", "256,0", "a,b", ""] {
            assert!(parse_laser(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn chatter_words_and_reactions() {
        assert_eq!(parse_chatter("lively").unwrap(), Chatter::Lively);
        assert!(parse_chatter("Lively").is_err());
        assert_eq!(parse_handoff("off").unwrap(), Policy::Off);
        assert_eq!(parse_handoff("pause").unwrap(), Policy::Pause);
        assert!(parse_handoff("mute").is_err());
        assert_eq!(parse_words("  hi\nthere ").unwrap().as_str(), "hi there");
        assert!(parse_words(&"x".repeat(41)).is_err());
        assert!(parse_words("\u{202E}").is_err());
        assert_eq!(
            parse_reaction("tractorBeam").unwrap(),
            Reaction::TractorBeam
        );
        let e = parse_reaction("beam").unwrap_err().to_string();
        assert!(
            e.contains("ufo") && e.contains("flyby") && e.contains("hype"),
            "{e}"
        );
        // Every reaction can be sent, the three past 0.4.0's included.
        for r in Reaction::ALL {
            assert_eq!(parse_reaction(r.name()).unwrap(), r);
        }
        let cli = Cli::try_parse_from([
            "mosh",
            "join",
            "-",
            "--react",
            "headbang",
            "--react",
            "dizzy",
            "--react=hype",
        ]);
        let Cmd::Join { common, .. } = cli.unwrap().cmd else {
            panic!("not a join")
        };
        assert_eq!(
            common.react,
            vec![Reaction::Headbang, Reaction::Dizzy, Reaction::Hype]
        );
        let cli = Cli::try_parse_from(["mosh", "join", "-", "--say=hi", "--react", "ufo"]);
        let Cmd::Join { common, .. } = cli.unwrap().cmd else {
            panic!("not a join")
        };
        assert_eq!(
            common.chatter,
            Chatter::Off,
            "a headless peer keeps quiet by default"
        );
        assert_eq!((common.say.len(), common.react), (1, vec![Reaction::Ufo]));
        // A refused line names its place, never its text.
        let says = ["hi".to_owned(), "my secret plans\u{202E}".repeat(4)];
        let e = format!("{:#}", parse_says(&says).unwrap_err());
        assert!(e.contains("--say number 2") && !e.contains("secret"), "{e}");
        assert_eq!(parse_says(&says[..1]).unwrap()[0].as_str(), "hi");
        let worn = "12,1,5,3,7,2,3,5,4,2,3,28,150,60,90,120,170,10,199";
        assert_eq!(
            parse_look(worn)
                .unwrap()
                .bytes()
                .map(|b| b.to_string())
                .join(","),
            worn
        );
        for bad in [
            "",
            "1,2,3",
            "14,1,5,3,7,2,3,5,4,2,3,28,150,60,90,120,170,10,199",
            "a",
        ] {
            assert!(parse_look(bad).is_err(), "{bad:?}");
        }
        let cli = Cli::try_parse_from(["mosh", "join", "-", &format!("--look={worn}")]);
        let Cmd::Join { common, .. } = cli.unwrap().cmd else {
            panic!("not a join")
        };
        assert_eq!(common.look, Some(parse_look(worn).unwrap()));
        // A feeling is named by one of the seven, and a refusal names the flag, never the text.
        assert_eq!(parse_feel(None).unwrap(), Feeling::Plain);
        for f in Feeling::ALL {
            assert_eq!(parse_feel(Some(f.name())).unwrap(), f);
        }
        let e = format!("{:#}", parse_feel(Some("hush-hush plans")).unwrap_err());
        assert!(e.contains("--feel") && e.contains("wholesome"), "{e}");
        assert!(!e.contains("hush"), "{e}");
        let cli = Cli::try_parse_from(["mosh", "join", "-", "--say=hi", "--feel=weird"]);
        let Cmd::Join { common, .. } = cli.unwrap().cmd else {
            panic!("not a join")
        };
        assert_eq!(common.feel.as_deref(), Some("weird"));
        let e = Cli::try_parse_from(["mosh", "join", "--feel", "weird", "TICKETxyz"])
            .unwrap_err()
            .to_string();
        assert!(!e.contains("TICKETxyz"), "{e}");
        // A line that starts like a flag is still a line, never an "unexpected argument".
        let cli = Cli::try_parse_from(["mosh", "join", "-", "--say=-psecret", "--say=--x"]);
        let Cmd::Join { common, .. } = cli.unwrap().cmd else {
            panic!("not a join")
        };
        assert_eq!(common.say, ["-psecret", "--x"]);
        // Without the `=`, clap refuses at once and echoes neither the words nor what follows.
        for argv in [
            ["mosh", "join", "--say", "secret", "TICKETxyz"],
            ["mosh", "join", "--say", "--react", "TICKETxyz"],
        ] {
            let e = Cli::try_parse_from(argv).unwrap_err().to_string();
            assert!(!e.contains("secret") && !e.contains("TICKETxyz"), "{e}");
        }
    }

    #[test]
    fn turns_specs() {
        use mosh_core::turns::DEFAULT_LONG_SONG_MS;
        let spec = |s: &str| parse_turns(s).unwrap();
        let plain = |preset, shuffle, each| {
            TurnRule::following(preset, each, shuffle, Slot::Song, DEFAULT_LONG_SONG_MS)
        };
        let with = |slot, long_song_ms, rule: TurnRule| TurnRule {
            slot,
            long_song_ms,
            ..rule
        };
        assert_eq!(spec("in-turn"), plain(Preset::InTurn, false, 1));
        assert_eq!(spec("snake:2"), plain(Preset::Snake, false, 2));
        assert_eq!(spec("shuffle:9"), plain(Preset::InTurn, true, 9));
        assert_eq!(spec("in-turn:1"), spec("in-turn"));
        assert_eq!(
            spec("in-turn,time:30,cut"),
            with(
                Slot::Time {
                    ms: 30_000,
                    cut: true
                },
                DEFAULT_LONG_SONG_MS,
                plain(Preset::InTurn, false, 1)
            )
        );
        assert_eq!(
            spec("snake:3,time:10,long:30"),
            with(
                Slot::Time {
                    ms: 10_000,
                    cut: false
                },
                30 * 60_000,
                plain(Preset::Snake, false, 3)
            )
        );
        assert_eq!(spec("shuffle,long:5").long_song_ms, 5 * 60_000);
        assert!(matches!(
            spec("in-turn,time:3600").slot,
            Slot::Time { ms: 3_600_000, .. }
        ));
        for bad in [
            "",
            "rr",
            "in-turn:",
            "in-turn:0",
            "in-turn:10",
            "in-turn:x",
            "snake:-1",
            "in-turn,time:9",
            "in-turn,time:3601",
            "in-turn,time:",
            "in-turn,time:99999999999999999999",
            "in-turn,cut",
            "in-turn,long:4",
            "in-turn,long:31",
            "in-turn,time:30,time:40",
            "in-turn,time:30,cut,cut",
            "in-turn,,",
            "in-turn,fast",
        ] {
            assert!(parse_turns(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn turns_and_mode_conflict() {
        let line = |extra: &[&str]| {
            let mut v = vec!["mosh", "host", "--turns", "in-turn"];
            v.extend(extra);
            Cli::try_parse_from(v)
        };
        assert!(line(&[]).is_ok());
        assert!(line(&["--mode", "queue"]).is_err());
        assert!(line(&["--mode", "open"]).is_err());
        let Cmd::Host { turns, .. } = line(&[]).unwrap().cmd else {
            panic!()
        };
        assert!(turns.is_some());
    }

    #[test]
    fn modes() {
        assert_eq!(parse_mode("open").unwrap(), ModeKind::Open);
        assert_eq!(parse_mode("elected").unwrap(), ModeKind::Elected);
        assert_eq!(parse_mode("queue").unwrap(), ModeKind::Queue);
        assert_eq!(
            parse_mode("rr:30").unwrap(),
            ModeKind::RoundRobin { turn_ms: 30_000 }
        );
        for bad in [
            "", "rr", "rr:", "rr:x", "rr:5", "rr:99999", "rr:-1", "fifo", "open:1",
        ] {
            assert!(parse_mode(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn publishes() {
        assert_eq!(parse_publish("tone:440").unwrap(), Publish::Tone(440.0));
        assert_eq!(
            parse_publish("app:Spotify").unwrap(),
            Publish::App("Spotify".into())
        );
        assert_eq!(
            parse_publish("app:a:b").unwrap(),
            Publish::App("a:b".into())
        );
        assert_eq!(parse_publish("everything").unwrap(), Publish::Everything);
        assert_eq!(parse_publish("device").unwrap(), Publish::Device(None));
        assert_eq!(
            parse_publish("device:mic").unwrap(),
            Publish::Device(Some("mic".into()))
        );
        for bad in [
            "",
            "tone",
            "tone:",
            "tone:abc",
            "tone:0",
            "tone:99999",
            "tone:NaN",
            "app",
            "app:",
            "device:",
            "all",
            "everything:1",
        ] {
            assert!(parse_publish(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn publish_kinds() {
        let kind = |s: &str| parse_publish(s).unwrap().kind();
        assert_eq!(kind("tone:440"), SourceKind::Apps);
        assert_eq!(kind("app:Spotify"), SourceKind::Apps);
        assert_eq!(kind("everything"), SourceKind::System);
        assert_eq!(kind("device"), SourceKind::Device);
        assert_eq!(kind("device:mic"), SourceKind::Device);
    }

    #[test]
    fn listens() {
        let k = StreamKey {
            member: MemberIdx(2),
            source: SourceId(7),
        };
        assert_eq!(parse_listen("stage").unwrap(), Listen::Stage);
        assert_eq!(parse_listen("mix").unwrap(), Listen::Mix);
        assert_eq!(parse_listen("solo:2:7").unwrap(), Listen::Solo(k));
        for bad in [
            "",
            "solo",
            "solo:2",
            "solo:2:",
            "solo:x:1",
            "solo:256:1",
            "solo:1:2:3",
            "mix:1",
        ] {
            assert!(parse_listen(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn votes() {
        let k = StreamKey {
            member: MemberIdx(0),
            source: SourceId(0),
        };
        assert_eq!(parse_vote("queue").unwrap(), VoteFor::OwnQueue);
        assert_eq!(parse_vote("0:0").unwrap(), VoteFor::Stream(k));
        for bad in ["", "queue:1", "0", "0:", "x:0", "256:0", "0:0:0"] {
            assert!(parse_vote(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn outputs() {
        assert_eq!(parse_output("device").unwrap(), OutputSpec::Device(None));
        assert_eq!(parse_output("none").unwrap(), OutputSpec::None);
        assert_eq!(
            parse_output("device:x").unwrap(),
            OutputSpec::Device(Some("x".into()))
        );
        assert_eq!(
            parse_output("wav:/tmp/a:b.wav").unwrap(),
            OutputSpec::Wav("/tmp/a:b.wav".into())
        );
        for bad in ["", "wav", "wav:", "device:", "none:1", "file:x"] {
            assert!(parse_output(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn durations() {
        let duration = |d: &str| Cli::try_parse_from(["mosh", "host", "--duration", d]);
        for good in ["0", "2.5", "86400"] {
            assert!(duration(good).is_ok(), "{good}");
        }
        for bad in ["inf", "-inf", "NaN", "1e30", "-1", "x", ""] {
            assert!(duration(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn whole_command_lines() {
        let c = Cli::try_parse_from([
            "mosh",
            "host",
            "--mode",
            "rr:20",
            "--publish",
            "tone:440",
            "--publish",
            "everything",
            "--output",
            "none",
            "--relays",
            "disabled",
            "--duration",
            "5",
        ])
        .unwrap();
        let Cmd::Host { mode, common, .. } = c.cmd else {
            panic!()
        };
        assert_eq!(mode, ModeKind::RoundRobin { turn_ms: 20_000 });
        assert_eq!(common.publish.len(), 2);
        assert_eq!(common.listen, Listen::Stage);
        assert_eq!(common.duration, Some(Duration::from_secs(5)));
        let c = Cli::try_parse_from([
            "mosh", "host", "--mode", "queue", "--queue", "a.wav", "--queue", "b.mp3",
        ])
        .unwrap();
        let Cmd::Host { mode, common, .. } = c.cmd else {
            panic!()
        };
        assert_eq!(mode, ModeKind::Queue);
        assert_eq!(
            common.queue,
            [
                QueueItem::File(PathBuf::from("a.wav")),
                QueueItem::File(PathBuf::from("b.mp3"))
            ]
        );
        assert!(!common.play_queue);
        for (flags, want) in [(&[][..], false), (&["--lock-mode"][..], true)] {
            let c = Cli::try_parse_from(["mosh", "host"].iter().chain(flags)).unwrap();
            let Cmd::Host { lock_mode, .. } = c.cmd else {
                panic!()
            };
            assert_eq!(lock_mode, want, "{flags:?}");
        }
        let c = Cli::try_parse_from([
            "mosh",
            "join",
            "mosh2abc",
            "--queue",
            "a.wav",
            "--play-queue",
        ]);
        let Cmd::Join { common, .. } = c.unwrap().cmd else {
            panic!()
        };
        assert!(common.play_queue);
        assert!(
            Cli::try_parse_from(["mosh", "join", "mosh2abc", "--play-queue"]).is_err(),
            "--play-queue needs a --queue track"
        );
        let c = Cli::try_parse_from(["mosh", "join", "mosh2abc", "--listen", "mix"]).unwrap();
        let Cmd::Join { ticket, common, .. } = c.cmd else {
            panic!()
        };
        assert_eq!(ticket, "mosh2abc");
        assert_eq!(common.output, OutputSpec::Device(None));
        assert!(!common.love);
        let c = Cli::try_parse_from(["mosh", "join", "mosh2abc", "--love"]).unwrap();
        let Cmd::Join { common, .. } = c.cmd else {
            panic!()
        };
        assert!(common.love);
        assert!(Cli::try_parse_from(["mosh", "join"]).is_err());
        assert!(Cli::try_parse_from(["mosh", "host", "--relays", "x"]).is_err());
        assert!(Cli::try_parse_from(["mosh", "host", "--publish", "tone:x"]).is_err());
    }

    #[test]
    fn invite_limits() {
        let host = |args: &[&str]| {
            let mut all = vec!["mosh", "host"];
            all.extend(args);
            Cli::try_parse_from(all).map(|c| match c.cmd {
                Cmd::Host {
                    invite_expires,
                    invite_uses,
                    ..
                } => (invite_expires, invite_uses),
                _ => panic!(),
            })
        };
        assert_eq!(host(&[]).unwrap(), (None, None));
        assert_eq!(
            host(&["--invite-expires", "30", "--invite-uses", "1"]).unwrap(),
            (Some(30), Some(1))
        );
        assert_eq!(
            host(&["--invite-expires", "10080"]).unwrap(),
            (Some(10_080), None)
        );
        for bad in [
            &["--invite-expires", "0"][..],
            &["--invite-expires", "10081"],
            &["--invite-expires", "-1"],
            &["--invite-uses", "0"],
            &["--invite-uses", "17"],
        ] {
            assert!(host(bad).is_err(), "{bad:?}");
        }
    }
}
