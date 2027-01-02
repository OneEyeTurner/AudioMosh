//! Control messages, audio datagram header, framing and limits.
//!
//! Every peer, the host included, is untrusted: each decoded message is validated against the
//! limits below and an over-limit message is an error, never clamped. The one exception is the
//! `Hello` name, which `room::join` checks, so a bad name gets a typed `BadName` reply.

use std::borrow::Cow;
use std::marker::PhantomData;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

use crate::avatar::Avatar;
use crate::chatter::{Feeling, Said, Say, Words};
use crate::ids::{MemberIdx, PeerAddr, SourceId, StreamKey};
use crate::invite::InviteToken;
use crate::latency::{self, Delay};
use crate::looks::Looks;
use crate::love::Play;
use crate::pass::Pass;
use crate::playing::{self, Playing};
use crate::progress::{self, Progress};
use crate::remote::{MediaAction, MediaResult};
use crate::room::{Effects, Intent, ModeKind, Reject, Repeat, RoomState, SourceInfo};
use crate::shot::Aim;
use crate::turns::{TurnRule, TurnsAt};

pub mod v20;
pub mod v30;
pub mod v31;
pub mod v35;

/// The newest protocol version, which this build offers first.
pub const ALPN: &[u8] = b"audiomosh/38";
/// The protocol of the builds whose members invite friends, which this build still speaks: its
/// room state has no mode lock (see [`v35`]), and only the host changes the mode.
pub const ALPN_36: &[u8] = b"audiomosh/36";
/// The protocol of the builds with the host's join code for its members' Discord profiles, which
/// this build still speaks: it differs from `/36` only in the message it lacks (see
/// [`Message::since`]), the host's code for its members' friend invites.
pub const ALPN_35: &[u8] = b"audiomosh/35";
/// The protocol of the builds whose guests bring a pass, which this build still speaks: it differs
/// only in the messages it lacks (see [`Message::since`]), the host's two join codes. 33, 34 and 37
/// are the friend link and the two names of the watch, which are no room versions.
pub const ALPN_32: &[u8] = b"audiomosh/32";
/// The protocol of the builds whose members can only listen, which this build still speaks: its
/// `Hello` carries no pass and its room state does not say who is verified (see [`v31`]).
pub const ALPN_31: &[u8] = b"audiomosh/31";
/// The protocol of the builds that report latency to the host, which this build still speaks: its
/// `Hello` and its room state do not say who only listens (see [`v30`]).
pub const ALPN_30: &[u8] = b"audiomosh/30";
/// The protocol of the builds that move a queued song, which this build still speaks: it differs
/// only in the messages it lacks (see [`Message::since`]), the latency messages.
pub const ALPN_29: &[u8] = b"audiomosh/29";
/// The protocol of the builds with the reactions headbang, dizzy and hype, which this build still
/// speaks: it differs only in the messages it lacks (see [`Message::since`]).
pub const ALPN_28: &[u8] = b"audiomosh/28";
/// The protocol of the builds with round robin, which this build still speaks: it differs only in
/// the reactions it lacks (see [`crate::chatter::Say::since`]).
pub const ALPN_27: &[u8] = b"audiomosh/27";
/// The protocol of the builds with Multi, which this build still speaks: it differs only in the
/// messages and reactions it lacks (see [`Message::since`]), and sees a round robin stage on a
/// queue only once the queue starts (see [`state_for`]).
pub const ALPN_26: &[u8] = b"audiomosh/26";
/// The protocol of the builds with action lasers and menu presence, which this build still speaks:
/// it differs in the messages it lacks (see [`Message::since`]) and gets the room in 0.4.0's layout
/// (see [`v20`]).
pub const ALPN_25: &[u8] = b"audiomosh/25";
/// The protocol of the builds with queue votes, which this build still speaks: it differs in the
/// messages it lacks (see [`Message::since`]) and gets the room in 0.4.0's layout (see [`v20`]).
pub const ALPN_24: &[u8] = b"audiomosh/24";
/// The protocol of the builds with temperament, which this build still speaks: it gets the room
/// state as 0.4.0 checks it (see [`state_for`]), in 0.4.0's layout (see [`v20`]).
pub const ALPN_23: &[u8] = b"audiomosh/23";
/// The protocol of the builds with the aliens' new lines, which this build still speaks: it
/// differs only in the messages it lacks (see [`Message::since`]), and gets the room state as 0.4.0
/// checks it (see [`state_for`]), in 0.4.0's layout (see [`v20`]).
pub const ALPN_22: &[u8] = b"audiomosh/22";
/// The protocol of the builds with song progress, which shipped in the dev builds from
/// 0.4.1-dev.98: it differs only in the messages it lacks (see [`Message::since`]), and gets the
/// room state as 0.4.0 checks it (see [`state_for`]), in 0.4.0's layout (see [`v20`]).
pub const ALPN_21: &[u8] = b"audiomosh/21";
/// The protocol of AudioMosh 0.4.0, which this build still speaks.
pub const ALPN_20: &[u8] = b"audiomosh/20";
/// Every protocol this build speaks, newest first: the order an accepting endpoint prefers.
pub const ALPNS: [&[u8]; 16] = [
    ALPN, ALPN_36, ALPN_35, ALPN_32, ALPN_31, ALPN_30, ALPN_29, ALPN_28, ALPN_27, ALPN_26, ALPN_25,
    ALPN_24, ALPN_23, ALPN_22, ALPN_21, ALPN_20,
];

/// A protocol version this build speaks. A connection speaks the one its ALPN negotiated, and
/// never carries a message newer than that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Version {
    /// `audiomosh/20`, AudioMosh 0.4.0.
    V20,
    /// `audiomosh/21`: song progress.
    V21,
    /// `audiomosh/22`: quips and answers past 0.4.0's (see [`crate::chatter::Say::since`]).
    V22,
    /// `audiomosh/23`: felt words and looks (see [`GuestMsg::SayFelt`], [`GuestMsg::Looks`]).
    V23,
    /// `audiomosh/24`: a vote for, and an Elected stage on, a queue that has not started.
    V24,
    /// `audiomosh/25`: action lasers and menu presence (see [`HostMsg::Shot`], [`GuestMsg::Busy`]).
    V25,
    /// `audiomosh/26`: Multi, its seats and their levels.
    V26,
    /// `audiomosh/27`: round robin turns that follow the song.
    V27,
    /// `audiomosh/28`: the reactions headbang, dizzy and hype (see
    /// [`crate::chatter::Reaction::since`]).
    V28,
    /// `audiomosh/29`: moving a queued song (see [`Intent::MoveQueued`]).
    V29,
    /// `audiomosh/30`: latency to the host (see [`HostMsg::Delays`], [`GuestMsg::OwnDelay`]).
    V30,
    /// `audiomosh/31`: members that only listen (see [`crate::room::Member::listen_only`]).
    V31,
    /// `audiomosh/32`: the pass in `Hello` and the verified mark (see
    /// [`crate::room::Member::verified`]).
    V32,
    /// `audiomosh/35`: the host's join code for its members' Discord profiles (see
    /// [`HostMsg::ProfileJoin`]).
    V35,
    /// `audiomosh/36`: the host's code for its members' friend invites (see
    /// [`HostMsg::MemberInvite`]).
    V36,
    /// `audiomosh/38`: the mode lock (see [`crate::room::RoomState::mode_locked`]).
    V38,
}

impl Version {
    pub const NEWEST: Version = Version::V38;

    /// The version a negotiated ALPN names, or `None` for one this build does not speak.
    pub fn from_alpn(alpn: &[u8]) -> Option<Version> {
        match alpn {
            ALPN => Some(Version::V38),
            ALPN_36 => Some(Version::V36),
            ALPN_35 => Some(Version::V35),
            ALPN_32 => Some(Version::V32),
            ALPN_31 => Some(Version::V31),
            ALPN_30 => Some(Version::V30),
            ALPN_29 => Some(Version::V29),
            ALPN_28 => Some(Version::V28),
            ALPN_27 => Some(Version::V27),
            ALPN_26 => Some(Version::V26),
            ALPN_25 => Some(Version::V25),
            ALPN_24 => Some(Version::V24),
            ALPN_23 => Some(Version::V23),
            ALPN_22 => Some(Version::V22),
            ALPN_21 => Some(Version::V21),
            ALPN_20 => Some(Version::V20),
            _ => None,
        }
    }

    /// The number its ALPN ends in: 29 for `audiomosh/29`.
    pub fn number(self) -> u16 {
        match self {
            Version::V20 => 20,
            Version::V21 => 21,
            Version::V22 => 22,
            Version::V23 => 23,
            Version::V24 => 24,
            Version::V25 => 25,
            Version::V26 => 26,
            Version::V27 => 27,
            Version::V28 => 28,
            Version::V29 => 29,
            Version::V30 => 30,
            Version::V31 => 31,
            Version::V32 => 32,
            Version::V35 => 35,
            Version::V36 => 36,
            Version::V38 => 38,
        }
    }
}

/// The far end of a control connection, as the sender needs to know it: the version it speaks,
/// and, when the host writes to a member, which member it is. The one place the engine says what
/// a peer reads: [`encode_frame_for`] and [`FrameDecoder::speaking`] turn it into bytes and back,
/// so no other code branches on a version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub version: Version,
    /// The member a host writes to, once it has an index. A `Welcome` names its own receiver.
    pub member: Option<MemberIdx>,
}

impl Peer {
    /// A peer that is no member yet, or whose index does not matter.
    pub fn new(version: Version) -> Peer {
        Peer {
            version,
            member: None,
        }
    }

    pub fn member(self, member: MemberIdx) -> Peer {
        Peer {
            member: Some(member),
            ..self
        }
    }
}

impl From<Version> for Peer {
    fn from(version: Version) -> Peer {
        Peer::new(version)
    }
}

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
pub const FRAME_SAMPLES: usize = 960;
/// Fits the largest valid `RoomState` (about 141 KiB with 4-byte characters everywhere).
pub const MAX_CONTROL_FRAME: usize = 256 * 1024;
pub const MAX_OPUS_PAYLOAD: usize = 1100;

pub const MAX_MEMBERS: usize = 16;
/// Former hosts a room remembers, so each host after them lets them back in on their keys.
pub const MAX_FORMER: usize = 4;
pub const MAX_NAME_CHARS: usize = 32;
pub const MAX_LABEL_CHARS: usize = 64;
pub const MAX_TITLE_CHARS: usize = 128;
pub const MAX_QUEUE: usize = 200;
/// Seats on a Multi stage.
pub const MAX_STAGE: usize = 4;
/// A seat's level in percent. A seat only turns its stream down.
pub const MAX_SEAT_LEVEL: u8 = 100;
/// How many more times a queue entry may be set to play: 10 plays in all.
pub const MAX_REPEAT: u8 = 9;
/// Speeds a queued track may play at, in percent.
pub const SPEEDS: std::ops::RangeInclusive<u16> = 50..=200;
/// How far a queued track's pitch may move from the track's own, in semitones either way.
pub const MAX_PITCH: u8 = 12;
/// The most bass boost a queued track may get, in dB.
pub const MAX_BASS_DB: u8 = 12;
/// The most reverb mix a queued track may get, in percent.
pub const MAX_REVERB: u8 = 100;
pub const MAX_SOURCES_PER_MEMBER: usize = 8;
pub const MAX_SUBSCRIPTIONS: usize = MAX_MEMBERS * MAX_SOURCES_PER_MEMBER;
pub const MIN_TURN_MS: u64 = 10_000;
/// A relay URL in a member's address, in ASCII characters.
pub const MAX_RELAY_URL_CHARS: usize = 256;
/// Direct addresses in a member's address.
pub const MAX_DIRECT_ADDRS: usize = 8;
pub const MAX_TURN_MS: u64 = 60 * 60 * 1000;
/// The largest epoch, term or join order in a state. An honest room stays far below it, and
/// every value up to it is exact as a JavaScript number, so the UI orders snapshots right. A
/// guest may run the reducer on a state it received, so the cap also keeps its counters from
/// overflowing.
pub const MAX_COUNT: u64 = (1 << 53) - 1;

/// The token matches no invite, or the key is the host's own or not a member a searcher knows. No
/// message comes with it.
pub const CLOSE_UNKNOWN_INVITE: u32 = 1;
pub const CLOSE_PROTOCOL: u32 = 2;
pub const CLOSE_KICKED: u32 = 3;
pub const CLOSE_ROOM_ENDED: u32 = 4;
pub const CLOSE_REPLACED: u32 = 5;
/// The host handed the room to another member, whose index is the reason's one byte, or stepped
/// down with no one to hand to, with an empty reason. A guest that is still joining or knocking
/// has no state to follow, so it ends its join.
pub const CLOSE_MOVED: u32 = 6;
/// The closing side left the room. A host removes a guest that closes with this at once, whether
/// or not its `Bye` arrived first.
pub const CLOSE_LEFT: u32 = 7;
/// TLS alert 120, `no_application_protocol`: the far end speaks none of the dialed ALPNs, so it
/// runs another version.
pub const NO_ALPN: u8 = 120;
/// The token a member brings back to its room: it is let in on its key.
pub const ON_KEY: InviteToken = InviteToken([0; 16]);

/// The longest join code. Discord keeps a join secret of at most 128 bytes.
pub const MAX_JOIN_CODE_CHARS: usize = 128;

/// First byte of every audio datagram.
pub const DATAGRAM_KIND: u8 = 0x01;
pub const DATAGRAM_HEADER_LEN: usize = 7;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WireError {
    #[error("control frame declares {0} bytes, over the limit")]
    FrameTooLarge(usize),
    #[error("postcard decode failed: {0}")]
    Decode(#[from] postcard::Error),
    #[error("trailing bytes after message")]
    Trailing,
    #[error("limit violated: {0}")]
    Limit(&'static str),
    #[error("frame decoder already failed")]
    Poisoned,
    #[error("message newer than the connection's version")]
    TooNew,
    #[error("bad datagram kind {0:#04x}")]
    BadKind(u8),
    #[error("datagram shorter than its header")]
    Short,
    #[error("opus payload of {0} bytes is over the limit")]
    PayloadTooLarge(usize),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GuestMsg {
    /// The invite token from the ticket, which the host checks in constant time, where the
    /// sender can be reached if it becomes the host, its alien, which decoding checks, and whether
    /// it only listens. A peer before [`Version::V31`] leaves out `listen_only` (see [`v30`]).
    /// `pass` is the sender's pass when it has signed in, parsed and not yet checked: bytes that
    /// are no pass read as `None`, and the host believes only [`Pass::verify`]. A peer before
    /// [`Version::V32`] leaves it out (see [`v31`]).
    Hello {
        invite: InviteToken,
        name: String,
        addr: PeerAddr,
        avatar: Avatar,
        listen_only: bool,
        #[serde(with = "crate::pass::optional")]
        pass: Option<Pass>,
    },
    Intent(Intent),
    Subscribe(Vec<StreamKey>),
    Bye,
    /// From a host that lost every guest, to a member it knew: is this endpoint hosting the room?
    /// The first message of a connection, like `Hello`. It carries nothing: the receiver answers
    /// only a key it knows, which the TLS handshake proved.
    Probe,
    /// What one of the sender's live shares plays now, or `None` to show nothing.
    Playing(SourceId, Option<Playing>),
    /// The sender favorited the play on stage. See [`crate::love`].
    Love(Play),
    /// A media key pressed on the stream the sender sees on stage. The host checks it and sends
    /// it on to that stream's member only.
    Press(StreamKey, MediaAction),
    /// The sharer's answer to the host's `Press` with this id.
    Answer(u32, MediaResult),
    /// What the sender's alien says. The host checks it against its floor and shows it to the
    /// room as `Said`, stamped with the sender's index from the connection.
    Say(Say),
    /// The play on stage that is one of the sender's favorites, or None. Sets or clears the
    /// sender's `loves_current` flag. See [`crate::love::Fans`].
    LovesCurrent(Option<Play>),
    /// How far one of the sender's shares, the queue source included, has played, or `None` to
    /// show nothing. Since [`Version::V21`].
    Progress(SourceId, Option<Progress>),
    /// Typed words with the feeling the sender picked for them. The host treats them as `Say`
    /// and shows them as `HostMsg::SaidFelt`. Since [`Version::V23`]; an older host is sent
    /// `Say(Typed(words))` instead (see [`Message::older`]).
    SayFelt(Words, Feeling),
    /// How the sender's alien and its bubbles look: its temperament and tint, and later parts.
    /// The host keeps the newest of each member and sends them all on (`HostMsg::Looks`).
    /// Since [`Version::V23`]; an older host is sent nothing.
    Looks(Looks),
    /// The byte of the menu the sender works in, or `None` for none. Said again every
    /// `busy::RESTATE_MS` while a menu is open; the host keeps the latest. A byte the host does
    /// not know reads as `Menu::Other`. See [`crate::busy`]. Since [`Version::V25`].
    Busy(Option<u8>),
    /// The sender's own buffer and output delay in ms: how long audio waits in it before its ears
    /// hear it. Said every `latency::EVERY_MS`; the host keeps the latest. Since [`Version::V30`];
    /// an older host is sent nothing.
    OwnDelay(u16),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostMsg {
    Welcome {
        you: MemberIdx,
        state: RoomState,
    },
    State(RoomState),
    Rejected(Reject),
    Kicked,
    /// The invite needs the host's approval: wait for `Welcome` or `Rejected`. Sent at most
    /// once, and only as the first message.
    Knocking,
    /// The answer to a `Probe` from an endpoint that hosts the room, at `term`.
    Claim {
        term: u64,
    },
    /// The host ended the room for everyone. The last message, like `Kicked`.
    Ended,
    /// What a share plays now, or `None` to show nothing. After `Welcome`, one for each share
    /// that shows something, then one whenever that changes.
    Playing(StreamKey, Option<Playing>),
    /// Sent only to the owner of `play`: member `by` favorited it. See [`crate::love`].
    Loved {
        by: MemberIdx,
        play: Play,
    },
    /// A member pressed a media key on the receiver's share `source`, which is on stage. `from`
    /// is the sender the host saw. Answer with `GuestMsg::Answer(id, ..)`.
    Press {
        id: u32,
        from: MemberIdx,
        source: SourceId,
        action: MediaAction,
    },
    /// How the receiver's press of `action` on `key` went.
    Answer {
        key: StreamKey,
        action: MediaAction,
        result: MediaResult,
    },
    /// A bubble the room shows: what one member's alien says. Sent to every member, the sender
    /// included, once the host's floor lets it through.
    Said(Said),
    /// How far a share has played, aged to when the host sent it, or `None` to show nothing.
    /// After `Welcome` and the songs, one for each share with progress, then one whenever that
    /// changes. Since [`Version::V21`].
    Progress(StreamKey, Option<Progress>),
    /// A bubble of typed words with the feeling its sender picked: what `Said` shows, and sent
    /// instead of it only to a member on [`Version::V23`]. An older member is sent `Said`, which
    /// shows the words plainly (see [`Message::older`]).
    SaidFelt {
        id: u64,
        from: MemberIdx,
        words: Words,
        feeling: Feeling,
    },
    /// Every member's looks that the room knows: the whole table, at most [`MAX_MEMBERS`]
    /// entries, one per member in index order as this build writes it. A member that sent none
    /// has no entry. Since [`Version::V23`]; an older
    /// member is sent nothing.
    Looks(Vec<(MemberIdx, Looks)>),
    /// Member `from` changed what `aim` names: its alien shoots it. Sent to every member, the
    /// shooter included. A receiver parses `aim` with `Target::parse` and ignores one it cannot.
    /// See [`crate::shot`]. Since [`Version::V25`].
    Shot {
        from: MemberIdx,
        aim: Aim,
    },
    /// Every member at work in a menu, with the menu's byte, at most [`MAX_MEMBERS`]. After
    /// `Welcome`, once when anyone is at work, then whenever it changes. See [`crate::busy`].
    /// Since [`Version::V25`].
    Busy(Vec<(MemberIdx, u8)>),
    /// The round robin turns, or `None` outside round robin. The host sends it after the state
    /// that matches it whenever the turns change, and once after `Welcome` to a member who joins.
    /// A `RoomState` never carries them, so every version shares its bytes: round robin shows a
    /// peer before `/27` only the turn on stage, in its `turn_ms`. Since [`Version::V27`].
    Turns(Option<TurnsAt>),
    /// Every guest's network round trip to the host, with the own delay it said, at most
    /// [`MAX_MEMBERS`] rows in strictly ascending member order. The host is not in it. After
    /// `Welcome`, once when it has a row, then whenever it changes. See [`crate::latency`]. Since
    /// [`Version::V30`]; an older member is sent nothing.
    Delays(Vec<(MemberIdx, Delay)>),
    /// The host's Discord join code, for its members to offer on their own profiles, or `None`
    /// while it shares none. After `Welcome`, once when there is one, then whenever it changes.
    /// The receiver believes only a code that names the key of the connection it came on. Since
    /// [`Version::V35`]; an older member is sent nothing.
    ProfileJoin(Option<ProfileJoinCode>),
    /// The code of the invite the host keeps for its members' friends, or `None` while its members
    /// may invite nobody. After `Welcome`, once when there is one, then whenever it changes. The
    /// receiver believes only a code that names the key of the connection it came on. Since
    /// [`Version::V36`]; an older member is sent nothing.
    MemberInvite(Option<ProfileJoinCode>),
}

/// The join code of an invite the host makes for its members to pass on: a ticket with no address,
/// as `mosh2` and lowercase base32. It carries an invite token, so `Debug` never prints it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProfileJoinCode(String);

impl ProfileJoinCode {
    pub fn new(code: String) -> Result<ProfileJoinCode, WireError> {
        let code = ProfileJoinCode(code);
        code.check()?;
        Ok(code)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn check(&self) -> Result<(), WireError> {
        let body = self.0.strip_prefix("mosh2").unwrap_or_default();
        let base32 = |b: u8| matches!(b, b'a'..=b'z' | b'2'..=b'7');
        if self.0.len() <= MAX_JOIN_CODE_CHARS && !body.is_empty() && body.bytes().all(base32) {
            Ok(())
        } else {
            Err(WireError::Limit("bad join code"))
        }
    }
}

impl std::fmt::Debug for ProfileJoinCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProfileJoinCode(..)")
    }
}

/// A control message that can be framed and that knows its own limits.
pub trait Message: Serialize + DeserializeOwned + Clone {
    fn validate(&self) -> Result<(), WireError>;
    /// The first version that knows this message. A variant added later goes last in its enum,
    /// so every older message keeps its bytes, and registers its version here.
    fn since(&self) -> Version;
    /// This message as a peer that speaks `version`, and knows it, reads it. A message whose
    /// meaning grew says here what an older peer gets instead.
    fn for_version(&self, _version: Version) -> Cow<'_, Self> {
        Cow::Borrowed(self)
    }
    /// What a connection on an older version gets in this message's place, when there is
    /// something an older peer shows as much as it can. `None` sends such a peer nothing.
    fn older(&self) -> Option<Self> {
        None
    }
    /// The postcard body of this message in the shape `peer`'s version reads it, once
    /// [`Message::for_version`] has said what that peer gets.
    fn body_for(&self, _peer: Peer) -> Vec<u8> {
        to_body(self)
    }
    /// The message a peer at `version` wrote in `body`, which must hold nothing else.
    fn read_body(_version: Version, body: &[u8]) -> Result<Self, WireError> {
        from_body(body)
    }
}

fn to_body<T: Serialize>(msg: &T) -> Vec<u8> {
    postcard::to_stdvec(msg).expect("postcard serializes these types infallibly")
}

fn from_body<T: DeserializeOwned>(body: &[u8]) -> Result<T, WireError> {
    let (msg, rest) = postcard::take_from_bytes::<T>(body)?;
    if rest.is_empty() {
        Ok(msg)
    } else {
        Err(WireError::Trailing)
    }
}

impl Message for GuestMsg {
    fn validate(&self) -> Result<(), WireError> {
        match self {
            // `join` checks the name, so a bad one gets a typed `BadName` instead of a dropped
            // connection.
            GuestMsg::Hello { addr, .. } => check_addr(addr),
            GuestMsg::Intent(i) => validate_intent(i),
            GuestMsg::Subscribe(keys) if keys.len() > MAX_SUBSCRIPTIONS => {
                Err(WireError::Limit("too many subscriptions"))
            }
            // Fixed-size values the host checks against the room: a play names the play on stage.
            GuestMsg::Subscribe(_)
            | GuestMsg::Bye
            | GuestMsg::Probe
            | GuestMsg::Love(_)
            | GuestMsg::Press(..)
            | GuestMsg::Answer(..)
            | GuestMsg::LovesCurrent(_) => Ok(()),
            GuestMsg::Playing(_, p) => check_playing(p),
            // Decoding cleaned and checked typed words, quips, replies and reactions.
            GuestMsg::Say(_) => Ok(()),
            GuestMsg::Progress(_, p) => check_progress(p),
            // Decoding cleaned the words, and a feeling byte no build knows reads as plain.
            GuestMsg::SayFelt(..) => Ok(()),
            GuestMsg::Looks(l) => check_looks(l),
            // Every byte names a menu: an unknown one reads as `Menu::Other`.
            GuestMsg::Busy(_) => Ok(()),
            GuestMsg::OwnDelay(ms) if *ms > latency::MAX_MS => {
                Err(WireError::Limit("delay too large"))
            }
            GuestMsg::OwnDelay(_) => Ok(()),
        }
    }

    fn since(&self) -> Version {
        // No wildcard: a new message, or a new intent, does not build until it names its version.
        match self {
            GuestMsg::Hello { .. }
            | GuestMsg::Subscribe(_)
            | GuestMsg::Bye
            | GuestMsg::Probe
            | GuestMsg::Playing(..)
            | GuestMsg::Love(_)
            | GuestMsg::Press(..)
            | GuestMsg::Answer(..)
            | GuestMsg::LovesCurrent(_) => Version::V20,
            GuestMsg::Say(say) => say.since(),
            GuestMsg::Intent(
                Intent::Publish(..)
                | Intent::Unpublish(_)
                | Intent::SetMode(
                    ModeKind::Open
                    | ModeKind::Elected
                    | ModeKind::RoundRobin { .. }
                    | ModeKind::Queue,
                )
                | Intent::TakeStage(_)
                | Intent::Vote(_)
                | Intent::Enqueue { .. }
                | Intent::RemoveQueued(_)
                | Intent::Skip(_)
                | Intent::TrackEnded { .. }
                | Intent::SetRepeat { .. }
                | Intent::SetEffects { .. }
                | Intent::SetHeir(_)
                | Intent::SetAvatar(_),
            ) => Version::V20,
            GuestMsg::Progress(..) => Version::V21,
            GuestMsg::SayFelt(..) | GuestMsg::Looks(_) => Version::V23,
            GuestMsg::Busy(_) => Version::V25,
            GuestMsg::Intent(
                Intent::SetMode(ModeKind::Multi)
                | Intent::LeaveStage(_)
                | Intent::SetSeatLevel { .. },
            ) => Version::V26,
            GuestMsg::Intent(Intent::SetTurns { .. } | Intent::PassTurn) => Version::V27,
            GuestMsg::Intent(Intent::MoveQueued { .. }) => Version::V29,
            GuestMsg::OwnDelay(_) => Version::V30,
            GuestMsg::Intent(Intent::SetModeLock(_)) => Version::V38,
        }
    }

    fn older(&self) -> Option<GuestMsg> {
        match self {
            GuestMsg::SayFelt(words, _) => Some(GuestMsg::Say(Say::Typed(words.clone()))),
            _ => None,
        }
    }

    fn body_for(&self, peer: Peer) -> Vec<u8> {
        if peer.version < Version::V31 {
            v30::guest_body_of(self)
        } else if peer.version < Version::V32 {
            v31::guest_body_of(self)
        } else {
            to_body(self)
        }
    }

    fn read_body(version: Version, body: &[u8]) -> Result<Self, WireError> {
        if version < Version::V31 {
            return v30::read_guest(body);
        }
        if version < Version::V32 {
            return v31::read_guest(body);
        }
        from_body(body)
    }
}

impl Message for HostMsg {
    fn validate(&self) -> Result<(), WireError> {
        match self {
            HostMsg::Welcome { state, .. } | HostMsg::State(state) => validate_state(state),
            HostMsg::Claim { term } if *term > MAX_COUNT => {
                Err(WireError::Limit("counter too large"))
            }
            HostMsg::Rejected(_)
            | HostMsg::Kicked
            | HostMsg::Knocking
            | HostMsg::Ended
            | HostMsg::Claim { .. }
            | HostMsg::Loved { .. }
            | HostMsg::Press { .. }
            | HostMsg::Answer { .. } => Ok(()),
            HostMsg::Playing(_, p) => check_playing(p),
            HostMsg::Said(s) if s.id > MAX_COUNT => Err(WireError::Limit("counter too large")),
            HostMsg::Said(_) => Ok(()),
            HostMsg::Progress(_, p) => check_progress(p),
            HostMsg::SaidFelt { id, .. } if *id > MAX_COUNT => {
                Err(WireError::Limit("counter too large"))
            }
            HostMsg::SaidFelt { .. } => Ok(()),
            HostMsg::Looks(table) => check_looks_table(table),
            // A receiver parses the aim: a kind it does not know is a newer host's, not an error.
            HostMsg::Shot { .. } => Ok(()),
            HostMsg::Busy(at_work) if at_work.len() > MAX_MEMBERS => {
                Err(WireError::Limit("too many members at work"))
            }
            HostMsg::Busy(_) => Ok(()),
            HostMsg::Turns(t) => check_turns(t),
            HostMsg::Delays(table) => latency::check(table).map_err(WireError::Limit),
            HostMsg::ProfileJoin(code) | HostMsg::MemberInvite(code) => {
                code.as_ref().map_or(Ok(()), ProfileJoinCode::check)
            }
        }
    }

    fn since(&self) -> Version {
        // No wildcard: a new message does not build until it names its version.
        match self {
            HostMsg::Rejected(Reject::EntryPlaying(_)) => Version::V29,
            HostMsg::Rejected(Reject::ModeLocked | Reject::ModeTooSoon) => Version::V38,
            HostMsg::Welcome { .. }
            | HostMsg::State(_)
            | HostMsg::Rejected(_)
            | HostMsg::Kicked
            | HostMsg::Knocking
            | HostMsg::Claim { .. }
            | HostMsg::Ended
            | HostMsg::Playing(..)
            | HostMsg::Loved { .. }
            | HostMsg::Press { .. }
            | HostMsg::Answer { .. } => Version::V20,
            HostMsg::Said(said) => said.say.since(),
            HostMsg::Progress(..) => Version::V21,
            HostMsg::SaidFelt { .. } | HostMsg::Looks(_) => Version::V23,
            HostMsg::Shot { .. } | HostMsg::Busy(_) => Version::V25,
            HostMsg::Turns(_) => Version::V27,
            HostMsg::Delays(_) => Version::V30,
            HostMsg::ProfileJoin(_) => Version::V35,
            HostMsg::MemberInvite(_) => Version::V36,
        }
    }

    fn older(&self) -> Option<HostMsg> {
        match self {
            HostMsg::SaidFelt {
                id, from, words, ..
            } => Some(HostMsg::Said(Said {
                id: *id,
                from: *from,
                say: Say::Typed(words.clone()),
            })),
            // A refused mode change reads to an older member as it always has.
            HostMsg::Rejected(Reject::ModeLocked | Reject::ModeTooSoon) => {
                Some(HostMsg::Rejected(Reject::NotHost))
            }
            _ => None,
        }
    }

    fn for_version(&self, version: Version) -> Cow<'_, Self> {
        let state = match self {
            HostMsg::Welcome { state, .. } | HostMsg::State(state) => state,
            _ => return Cow::Borrowed(self),
        };
        let Cow::Owned(state) = state_for(state, version) else {
            return Cow::Borrowed(self);
        };
        Cow::Owned(match self {
            HostMsg::Welcome { you, .. } => HostMsg::Welcome { you: *you, state },
            _ => HostMsg::State(state),
        })
    }

    fn body_for(&self, peer: Peer) -> Vec<u8> {
        if peer.version < Version::V26 {
            v20::body_of(self, peer.member)
        } else if peer.version < Version::V31 {
            v30::body_of(self)
        } else if peer.version < Version::V32 {
            v31::body_of(self)
        } else if peer.version < Version::V38 {
            v35::body_of(self)
        } else {
            to_body(self)
        }
    }

    fn read_body(version: Version, body: &[u8]) -> Result<Self, WireError> {
        if version < Version::V26 {
            return v20::read(body);
        }
        if version < Version::V31 {
            return v30::read(body);
        }
        if version < Version::V32 {
            return v31::read(body);
        }
        if version < Version::V38 {
            return v35::read(body);
        }
        from_body(body)
    }
}

/// The versions this build speaks in `range`, oldest first: the tests' list of older peers, so a
/// version that lands between needs no edit there.
#[cfg(test)]
pub(crate) fn spoken(range: impl std::ops::RangeBounds<Version>) -> Vec<Version> {
    let mut spoken: Vec<Version> = ALPNS
        .iter()
        .filter_map(|a| Version::from_alpn(a))
        .filter(|v| range.contains(v))
        .collect();
    spoken.sort();
    spoken
}

/// The room state as a peer that speaks `version` checks it. Before `audiomosh/24`, a peer refuses
/// a vote for an unpublished stream, and an Elected stage on a queue its owner has not started.
/// Before `/27`, it also refuses a round robin stage on such a queue. Each gets no vote for such a
/// queue, and an empty stage until the queue starts.
pub fn state_for(state: &RoomState, version: Version) -> Cow<'_, RoomState> {
    use crate::room::Mode;
    let unseen = |k: StreamKey| !state.is_published(k);
    let hides_elected = version < Version::V24;
    let hides_round_robin = version < Version::V27;
    let unseen_stage = state.first_seat().is_some_and(unseen)
        && match state.mode {
            Mode::Elected => hides_elected,
            Mode::RoundRobin { .. } => hides_round_robin,
            _ => false,
        };
    let unseen_vote = hides_elected && state.members.values().any(|m| m.vote.is_some_and(unseen));
    if !unseen_stage && !unseen_vote {
        return Cow::Borrowed(state);
    }
    let mut seen = state.clone();
    if hides_elected {
        for m in seen.members.values_mut() {
            m.vote = m.vote.filter(|k| !unseen(*k));
        }
    }
    if unseen_stage {
        seen.stage.clear();
    }
    Cow::Owned(seen)
}

/// True when `s` has between 1 and `max` chars (chars, not bytes) and none of them can break or
/// hide the text around it: controls, line and paragraph separators, interlinear annotation
/// characters, and bidi embeddings, overrides and isolates. Invisible characters such as joiners
/// stay allowed, because emoji, Persian and Hebrew text need them; `name_key` ignores them.
pub(crate) fn text_ok(s: &str, max: usize) -> bool {
    let n = s.chars().take(max + 1).count();
    (1..=max).contains(&n) && !s.chars().any(|c| c.is_control() || breaks_text(c))
}

/// `s` without the characters `text_ok` refuses, trimmed and cut to `max` characters. Empty when
/// nothing is left, so a caller picks its own fallback. Use it on text that comes from a file or
/// another program before it goes into a title or label.
pub fn clean_text(s: &str, max: usize) -> String {
    let kept: String = s
        .chars()
        .filter(|c| !c.is_control() && !breaks_text(*c))
        .collect();
    kept.trim().chars().take(max).collect()
}

pub(crate) fn breaks_text(c: char) -> bool {
    matches!(
        c,
        '\u{2028}'
            | '\u{2029}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// Unicode's Default_Ignorable_Code_Point: characters that render as nothing by themselves.
pub(crate) fn is_ignorable(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// Two members' names clash when this matches. It drops the characters that render as nothing
/// and collapses whitespace, so neither can make a second name that looks like the first.
pub(crate) fn name_key(name: &str) -> String {
    text_key(name)
}

/// Text as a person reads it, for telling whether two texts are the same: without the characters
/// that render as nothing, lowercased, with whitespace trimmed and collapsed to single spaces.
/// Member names clash by it, and a favorite song matches by it. The app's `favorites.ts` does the
/// same, and `favorites.cases.json` holds the cases both must agree on.
pub fn text_key(s: &str) -> String {
    let key: String = s
        .chars()
        .filter(|c| !is_ignorable(*c))
        .flat_map(char::to_lowercase)
        .collect();
    key.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The direction marks LRM, RLM and ALM are invisible but reorder the emoji and punctuation
/// around them, so a name with one could draw exactly like another member's. Titles and labels
/// keep them, because Hebrew and Arabic text uses them.
fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}')
}

/// A name a member may take: 1 to 32 characters that pass `text_ok`, no direction mark, and at
/// least one character that is not invisible. Exported so an app can check a name before it joins.
pub fn valid_name(name: &str) -> bool {
    let name = name.trim();
    text_ok(name, MAX_NAME_CHARS)
        && !name.chars().any(is_direction_mark)
        && !name_key(name).is_empty()
}

/// Whether two names clash, as `room::join` decides `NameTaken`. The host's knock cards mark a
/// guest whose name matches someone else's.
pub fn same_name(a: &str, b: &str) -> bool {
    name_key(a) == name_key(b)
}

fn check_name(name: &str) -> Result<(), WireError> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(WireError::Limit("bad name"))
    }
}

/// A source label the host accepts. Exported so a sender can check a label before it publishes.
pub fn valid_label(label: &str) -> bool {
    text_ok(label, MAX_LABEL_CHARS)
}

fn check_label(label: &str) -> Result<(), WireError> {
    if valid_label(label) {
        Ok(())
    } else {
        Err(WireError::Limit("bad label"))
    }
}

fn check_title(title: &str) -> Result<(), WireError> {
    if text_ok(title, MAX_TITLE_CHARS) {
        Ok(())
    } else {
        Err(WireError::Limit("bad title"))
    }
}

fn check_playing(p: &Option<Playing>) -> Result<(), WireError> {
    p.as_ref()
        .map_or(Ok(()), |p| playing::check(p).map_err(WireError::Limit))
}

fn check_progress(p: &Option<Progress>) -> Result<(), WireError> {
    p.as_ref()
        .map_or(Ok(()), |p| progress::check(p).map_err(WireError::Limit))
}

fn possible_members() -> Vec<MemberIdx> {
    (0..MAX_MEMBERS as u8).map(MemberIdx).collect()
}

fn check_turns(t: &Option<TurnsAt>) -> Result<(), WireError> {
    t.as_ref()
        .map_or(Ok(()), |t| t.check(&possible_members()))
        .map_err(WireError::Limit)
}

fn check_rule(rule: &TurnRule) -> Result<(), WireError> {
    rule.check(&possible_members()).map_err(WireError::Limit)
}

fn check_looks(looks: &Looks) -> Result<(), WireError> {
    if looks.within_limit() {
        Ok(())
    } else {
        Err(WireError::Limit("looks too long"))
    }
}

fn check_looks_table(table: &[(MemberIdx, Looks)]) -> Result<(), WireError> {
    if table.len() > MAX_MEMBERS {
        return Err(WireError::Limit("too many looks"));
    }
    table.iter().try_for_each(|(_, looks)| check_looks(looks))
}

fn check_turn(turn_ms: u64) -> Result<(), WireError> {
    if (MIN_TURN_MS..=MAX_TURN_MS).contains(&turn_ms) {
        Ok(())
    } else {
        Err(WireError::Limit("turn length"))
    }
}

/// A member's address: a relay URL of printable ASCII and a few direct addresses.
pub fn valid_addr(addr: &PeerAddr) -> bool {
    let relay_ok = addr.relay.as_ref().is_none_or(|r| {
        (1..=MAX_RELAY_URL_CHARS).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_graphic())
    });
    relay_ok && addr.direct.len() <= MAX_DIRECT_ADDRS
}

fn check_addr(addr: &PeerAddr) -> Result<(), WireError> {
    if valid_addr(addr) {
        Ok(())
    } else {
        Err(WireError::Limit("bad address"))
    }
}

fn check_info(info: &SourceInfo) -> Result<(), WireError> {
    check_label(&info.label)
}

pub fn validate_intent(intent: &Intent) -> Result<(), WireError> {
    match intent {
        Intent::Publish(_, info) => check_info(info),
        Intent::Enqueue { title, .. } => check_title(title),
        Intent::SetMode(ModeKind::RoundRobin { turn_ms }) => check_turn(*turn_ms),
        Intent::SetRepeat { repeat, .. } => check_repeat(*repeat),
        Intent::SetEffects { effects, .. } => check_effects(*effects),
        Intent::SetSeatLevel { level, .. } => check_seat_level(*level),
        Intent::SetTurns { rule, .. } => check_rule(rule),
        _ => Ok(()),
    }
}

fn check_repeat(repeat: Repeat) -> Result<(), WireError> {
    if repeat.is_valid() {
        Ok(())
    } else {
        Err(WireError::Limit("repeat count out of range"))
    }
}

fn check_seat_level(level: u8) -> Result<(), WireError> {
    if level <= MAX_SEAT_LEVEL {
        Ok(())
    } else {
        Err(WireError::Limit("seat level out of range"))
    }
}

fn check_effects(effects: Effects) -> Result<(), WireError> {
    if effects.is_valid() {
        Ok(())
    } else {
        Err(WireError::Limit("effects out of range"))
    }
}

/// Checks every limit, plus that the host, the heir, the seats, the fallback, votes and queue
/// owners point at things that exist, and that only an empty Open stage is free to claim.
pub fn validate_state(state: &RoomState) -> Result<(), WireError> {
    use crate::room::Mode;
    if state.members.len() > MAX_MEMBERS {
        return Err(WireError::Limit("too many members"));
    }
    if [state.epoch, state.term, state.next_join]
        .into_iter()
        .any(|n| n > MAX_COUNT)
    {
        return Err(WireError::Limit("counter too large"));
    }
    if state
        .mode_by
        .is_some_and(|m| !state.members.contains_key(&m))
    {
        return Err(WireError::Limit("mode set by a stranger"));
    }
    if state.members.get(&state.host).is_none_or(|m| m.is_away()) {
        return Err(WireError::Limit("host is not a connected member"));
    }
    if state
        .heir
        .is_some_and(|h| h == state.host || !state.members.contains_key(&h))
    {
        return Err(WireError::Limit("heir is not another member"));
    }
    if state.queue.len() > MAX_QUEUE {
        return Err(WireError::Limit("queue too long"));
    }
    if state.former.len() > MAX_FORMER {
        return Err(WireError::Limit("too many former hosts"));
    }
    if let Mode::RoundRobin { turn_ms, .. } = state.mode {
        check_turn(turn_ms)?;
    }
    let mut names = std::collections::BTreeSet::new();
    for m in state.members.values() {
        check_name(&m.name)?;
        if !names.insert(name_key(&m.name)) {
            return Err(WireError::Limit("two members share a name"));
        }
        check_addr(&m.addr)?;
        if m.sources.len() > MAX_SOURCES_PER_MEMBER {
            return Err(WireError::Limit("too many sources"));
        }
        for info in m.sources.values() {
            check_info(info)?;
        }
        let queue_vote =
            |v: StreamKey| v.source == SourceId::QUEUE && state.members.contains_key(&v.member);
        if m.vote
            .is_some_and(|v| !state.is_published(v) && !queue_vote(v))
        {
            return Err(WireError::Limit("vote for unpublished stream"));
        }
    }
    for e in &state.queue {
        check_title(&e.title)?;
        check_repeat(e.repeat)?;
        check_effects(e.effects)?;
        if !state.members.contains_key(&e.owner) {
            return Err(WireError::Limit("queue entry without owner"));
        }
    }
    check_seats(state)?;
    if state.fallback.is_some_and(|k| {
        state.mode != Mode::Queue || k.source == SourceId::QUEUE || !state.is_published(k)
    }) {
        return Err(WireError::Limit(
            "fallback is not a live share in Queue mode",
        ));
    }
    Ok(())
}

fn check_seats(state: &RoomState) -> Result<(), WireError> {
    use crate::room::Mode;
    let multi = state.mode == Mode::Multi;
    if state.stage.len() > if multi { MAX_STAGE } else { 1 } {
        return Err(WireError::Limit("too many seats"));
    }
    let mut seated = std::collections::BTreeSet::new();
    for seat in &state.stage {
        if !seated.insert(seat.key.member) {
            return Err(WireError::Limit("a member holds two seats"));
        }
        // In Open, Elected, Multi and RoundRobin a member's own queue holds a seat while it has a
        // track, before its owner publishes the queue source.
        let queue_turn = matches!(
            state.mode,
            Mode::Open | Mode::Elected | Mode::Multi | Mode::RoundRobin { .. }
        ) && seat.key.source == SourceId::QUEUE
            && state.has_queued(seat.key.member);
        if !state.is_published(seat.key) && !queue_turn {
            return Err(WireError::Limit("seat on unpublished stream"));
        }
        check_seat_level(seat.level)?;
        if !multi && (seat.level != MAX_SEAT_LEVEL || seat.set_by.is_some()) {
            return Err(WireError::Limit("seat level set outside Multi"));
        }
        if seat
            .set_by
            .is_some_and(|h| h == seat.key.member || !state.members.contains_key(&h))
        {
            return Err(WireError::Limit("seat level set by a stranger"));
        }
    }
    if state.claimable && (state.mode != Mode::Open || !state.stage.is_empty()) {
        return Err(WireError::Limit(
            "only an empty Open stage is free to claim",
        ));
    }
    Ok(())
}

/// The frame of `msg` for `peer`, as [`Message::for_version`] has it for the peer's version and in
/// the shape [`Message::body_for`] writes for it. A message newer than that version goes as
/// [`Message::older`] says, or not at all, so a peer never reads a message its version does not
/// know.
pub fn encode_frame_for<T: Message>(msg: &T, peer: impl Into<Peer>) -> Option<Vec<u8>> {
    let peer = peer.into();
    let msg = if msg.since() <= peer.version {
        msg.for_version(peer.version)
    } else {
        Cow::Owned(msg.older().filter(|older| older.since() <= peer.version)?)
    };
    Some(frame(&msg.body_for(peer)))
}

/// `u32` little-endian length, then the postcard body. Checks no version: a connection sends
/// with [`encode_frame_for`].
pub fn encode_frame<T: Message>(msg: &T) -> Vec<u8> {
    frame(&to_body(msg))
}

fn frame(body: &[u8]) -> Vec<u8> {
    debug_assert!(
        body.len() <= MAX_CONTROL_FRAME,
        "message over the frame cap"
    );
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// Reassembles control frames from arbitrary byte chunks. After any error the stream cannot be
/// resynchronised, so the decoder stays failed and the caller should drop the connection. A
/// message newer than the decoder's version is such an error: the peer broke its protocol.
pub struct FrameDecoder<T> {
    buf: Vec<u8>,
    failed: bool,
    version: Version,
    _msg: PhantomData<fn() -> T>,
}

impl<T: Message> Default for FrameDecoder<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Message> FrameDecoder<T> {
    /// A decoder for the newest version.
    pub fn new() -> Self {
        Self::speaking(Version::NEWEST)
    }

    /// A decoder for a connection that negotiated `version`.
    pub fn speaking(version: Version) -> Self {
        Self {
            buf: Vec::new(),
            failed: false,
            version,
            _msg: PhantomData,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        if !self.failed {
            self.buf.extend_from_slice(bytes);
        }
    }

    /// The next complete, validated message, or `None` when more bytes are needed.
    pub fn next_msg(&mut self) -> Result<Option<T>, WireError> {
        if self.failed {
            return Err(WireError::Poisoned);
        }
        let result = self.try_next();
        if result.is_err() {
            self.failed = true;
            self.buf = Vec::new();
        }
        result
    }

    fn try_next(&mut self) -> Result<Option<T>, WireError> {
        let Some(head) = self.buf.first_chunk::<4>() else {
            return Ok(None);
        };
        let len = u32::from_le_bytes(*head) as usize;
        if len > MAX_CONTROL_FRAME {
            return Err(WireError::FrameTooLarge(len));
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let msg = T::read_body(self.version, &self.buf[4..4 + len])?;
        msg.validate()?;
        if msg.since() > self.version {
            return Err(WireError::TooNew);
        }
        self.buf.drain(..4 + len);
        Ok(Some(msg))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioHeader {
    pub member: MemberIdx,
    pub source: SourceId,
    pub seq: u32,
}

/// Replaces the contents of `out` with header plus `payload`.
pub fn encode_datagram(
    header: &AudioHeader,
    payload: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), WireError> {
    if payload.len() > MAX_OPUS_PAYLOAD {
        return Err(WireError::PayloadTooLarge(payload.len()));
    }
    out.clear();
    out.extend_from_slice(&[DATAGRAM_KIND, header.member.0, header.source.0]);
    out.extend_from_slice(&header.seq.to_le_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

pub fn parse_datagram(datagram: &[u8]) -> Result<(AudioHeader, &[u8]), WireError> {
    let Some((head, payload)) = datagram.split_first_chunk::<DATAGRAM_HEADER_LEN>() else {
        return Err(WireError::Short);
    };
    if head[0] != DATAGRAM_KIND {
        return Err(WireError::BadKind(head[0]));
    }
    if payload.len() > MAX_OPUS_PAYLOAD {
        return Err(WireError::PayloadTooLarge(payload.len()));
    }
    let header = AudioHeader {
        member: MemberIdx(head[1]),
        source: SourceId(head[2]),
        seq: u32::from_le_bytes([head[3], head[4], head[5], head[6]]),
    };
    Ok((header, payload))
}

#[cfg(test)]
pub(crate) mod old_rules;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::PeerId;
    use crate::looks::{Laser, MAX_LOOKS, UNSET};
    use crate::mark::StageMark;
    use crate::room::{Member, Mode, QueueEntry, Seat, SourceKind, join};
    use crate::temper::{Temperament, Tint};
    use crate::turns::{
        Block, DEFAULT_LONG_SONG_MS, MAX_BLOCK_SLOTS, MAX_PAST_ROUNDS, MAX_RAN_MS,
        MAX_SEQUENCE_SLOTS, Mark, Phase, Played, Sequence, Slot, Turns,
    };

    #[test]
    fn same_name_matches_what_join_calls_taken() {
        assert!(same_name("Ada", "ada"));
        assert!(same_name(" Ada ", "Ada"));
        assert!(same_name("A\u{200B}da", "Ada"));
        assert!(same_name("Ada  Lovelace", "ada lovelace"));
        assert!(!same_name("Ada", "Adam"));
        assert!(!same_name("Ada", "Bob"));
    }
    use std::net::{Ipv6Addr, SocketAddr};

    fn info(label: &str) -> SourceInfo {
        SourceInfo {
            label: label.into(),
            kind: SourceKind::File,
            remote: Default::default(),
        }
    }
    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }
    #[test]
    fn clean_text_keeps_only_what_text_ok_accepts() {
        assert_eq!(clean_text("  a\u{0}b\n\u{202E}c\u{2066} ", 10), "abc");
        assert_eq!(clean_text("\u{202E}\t ", 10), "", "nothing left");
        assert_eq!(clean_text("שלום 🎵", 10), "שלום 🎵", "marks and emoji stay");
        let long = clean_text(&"é".repeat(300), MAX_TITLE_CHARS);
        assert_eq!(long.chars().count(), MAX_TITLE_CHARS);
        assert!(text_ok(&long, MAX_TITLE_CHARS));
    }

    fn sample_state() -> RoomState {
        let mut s = RoomState::default();
        join(&mut s, PeerId([1; 32]), "ann".into(), PeerAddr::default()).unwrap();
        join(&mut s, PeerId([2; 32]), "bo".into(), relay()).unwrap();
        s.heir = Some(MemberIdx(1));
        s.term = 3;
        let m = s.members.get_mut(&MemberIdx(1)).unwrap();
        m.sources.insert(SourceId(0), info("music"));
        m.vote = Some(key(1, 0));
        s.stage = vec![Seat::new(key(1, 0))];
        s.mode = Mode::Elected;
        s.queue.push(QueueEntry {
            id: 4,
            owner: MemberIdx(0),
            title: "song".into(),
            duration_ms: Some(1000),
            repeat: Repeat::Times(2),
            played: 1,
            effects: Effects {
                speed: 125,
                pitch: Some(-3),
                bass_db: 6,
                reverb: 0,
            },
        });
        s.epoch = 9;
        s
    }
    fn invite() -> InviteToken {
        InviteToken([7; 16])
    }
    fn relay() -> PeerAddr {
        PeerAddr {
            relay: Some("https://relay.example/".into()),
            direct: vec![SocketAddr::from(([127, 0, 0, 1], 4433))],
        }
    }

    fn guest_msgs() -> Vec<GuestMsg> {
        vec![
            GuestMsg::Hello {
                invite: invite(),
                name: "ann".into(),
                addr: relay(),
                avatar: Avatar::random([200; 8]),
                listen_only: false,
                pass: None,
            },
            GuestMsg::Intent(Intent::SetHeir(Some(MemberIdx(2)))),
            GuestMsg::Intent(Intent::SetHeir(None)),
            GuestMsg::Intent(Intent::Publish(SourceId(1), info("x"))),
            GuestMsg::Intent(Intent::Unpublish(SourceId(1))),
            GuestMsg::Intent(Intent::SetMode(ModeKind::RoundRobin { turn_ms: 20_000 })),
            GuestMsg::Intent(Intent::SetMode(ModeKind::Queue)),
            GuestMsg::Intent(Intent::TakeStage(key(1, 2))),
            GuestMsg::Intent(Intent::Vote(Some(key(1, 2)))),
            GuestMsg::Intent(Intent::Vote(None)),
            GuestMsg::Intent(Intent::Enqueue {
                title: "t".into(),
                duration_ms: None,
            }),
            GuestMsg::Intent(Intent::RemoveQueued(3)),
            GuestMsg::Intent(Intent::Skip(3)),
            GuestMsg::Intent(Intent::TrackEnded { id: 3, play: 2 }),
            GuestMsg::Intent(Intent::SetRepeat {
                id: 3,
                repeat: Repeat::Loop,
            }),
            GuestMsg::Intent(Intent::SetRepeat {
                id: 3,
                repeat: Repeat::Times(MAX_REPEAT),
            }),
            GuestMsg::Intent(Intent::SetAvatar(Avatar::random([9; 8]))),
            GuestMsg::Intent(Intent::SetEffects {
                id: 3,
                effects: Effects {
                    speed: *SPEEDS.end(),
                    pitch: Some(MAX_PITCH as i8),
                    bass_db: MAX_BASS_DB,
                    reverb: MAX_REVERB,
                },
            }),
            GuestMsg::Intent(Intent::SetEffects {
                id: 3,
                effects: Effects {
                    speed: *SPEEDS.start(),
                    ..Effects::NONE
                },
            }),
            GuestMsg::Subscribe(vec![key(0, 0), key(3, 255)]),
            GuestMsg::Bye,
            GuestMsg::Probe,
            GuestMsg::Playing(SourceId(0), Some(song())),
            GuestMsg::Playing(
                SourceId(0),
                Some(Playing {
                    paused: true,
                    ..song()
                }),
            ),
            GuestMsg::Playing(SourceId(1), None),
            GuestMsg::Love(Play::Queued { entry: u32::MAX }),
            GuestMsg::Love(Play::Live {
                key: key(1, 2),
                song: 0xDEAD_BEEF,
            }),
            GuestMsg::LovesCurrent(Some(Play::Queued { entry: 1 })),
            GuestMsg::LovesCurrent(None),
            GuestMsg::Progress(SourceId(0), Some(progress())),
            GuestMsg::Progress(
                SourceId::QUEUE,
                Some(Progress {
                    at_ms: progress::MAX_LENGTH_MS,
                    length_ms: progress::MAX_LENGTH_MS,
                    paused: true,
                }),
            ),
            GuestMsg::Progress(SourceId(1), None),
            GuestMsg::Intent(Intent::SetTurns {
                rule: rule(),
                seed: u64::MAX,
            }),
            GuestMsg::Intent(Intent::PassTurn),
            GuestMsg::Intent(Intent::SetModeLock(true)),
            GuestMsg::Busy(Some(1)),
            GuestMsg::Busy(Some(u8::MAX)),
            GuestMsg::Busy(None),
            GuestMsg::OwnDelay(0),
            GuestMsg::OwnDelay(latency::MAX_MS),
        ]
    }

    fn rule() -> TurnRule {
        TurnRule {
            sequence: Sequence {
                blocks: [(0, 2), (1, 1), (2, 3)]
                    .map(|(m, slots)| Block {
                        member: MemberIdx(m),
                        slots,
                    })
                    .to_vec(),
                follows: None,
                each: 1,
                shuffle: true,
            },
            slot: Slot::Time {
                ms: 90_000,
                cut: true,
            },
            long_song_ms: DEFAULT_LONG_SONG_MS,
        }
    }

    fn sample_turns() -> TurnsAt {
        let played = |m, slots, marks: &[Mark]| Played {
            member: Some(MemberIdx(m)),
            slots,
            marks: marks.to_vec(),
        };
        let round = vec![
            played(0, 2, &[Mark::Ended, Mark::Skipped]),
            played(1, 1, &[Mark::Absent]),
            played(2, 3, &[Mark::Passed; 3]),
        ];
        let turns = Turns {
            rule: rule(),
            next: Some(TurnRule {
                slot: Slot::Song,
                ..rule()
            }),
            seed: 0xFEED,
            round: 2,
            now: vec![
                played(2, 3, &[Mark::Ended]),
                played(0, 2, &[]),
                played(1, 1, &[]),
            ],
            at: 0,
            past: vec![round],
            phase: Phase::Timed {
                since_ms: 123_456,
                skipped: false,
            },
        };
        TurnsAt {
            turns,
            ran_ms: 95_000,
        }
    }

    fn progress() -> Progress {
        Progress {
            at_ms: 72_000,
            length_ms: 200_000,
            paused: false,
        }
    }

    fn song() -> Playing {
        Playing {
            title: "Song".into(),
            artist: "Artist".into(),
            art: Some(crate::playing::Art(crate::playing::test_jpeg(
                0xC0, 128, 128, 3,
            ))),
            paused: false,
        }
    }
    fn host_msgs() -> Vec<HostMsg> {
        vec![
            HostMsg::Welcome {
                you: MemberIdx(1),
                state: sample_state(),
            },
            HostMsg::State(sample_state()),
            HostMsg::Rejected(Reject::BadHeir),
            HostMsg::Rejected(Reject::RoomFull),
            HostMsg::Rejected(Reject::UnknownStream(key(1, 2))),
            HostMsg::Rejected(Reject::NotHosting),
            HostMsg::Kicked,
            HostMsg::Knocking,
            HostMsg::Rejected(Reject::InviteExpired),
            HostMsg::Rejected(Reject::TooManyKnocks),
            HostMsg::Claim { term: MAX_COUNT },
            HostMsg::Ended,
            HostMsg::Playing(key(1, 0), Some(song())),
            HostMsg::Playing(
                key(1, 0),
                Some(Playing {
                    paused: true,
                    artist: String::new(),
                    art: None,
                    ..song()
                }),
            ),
            HostMsg::Playing(key(1, 0), None),
            HostMsg::Loved {
                by: MemberIdx(2),
                play: Play::Queued { entry: 3 },
            },
            HostMsg::Loved {
                by: MemberIdx(0),
                play: Play::Live {
                    key: key(1, 0),
                    song: 7,
                },
            },
            HostMsg::Progress(key(1, 0), Some(progress())),
            HostMsg::Progress(key(1, 255), None),
            HostMsg::Turns(Some(sample_turns())),
            HostMsg::Turns(None),
            HostMsg::Shot {
                from: MemberIdx(2),
                aim: Aim {
                    kind: 6,
                    arg: u32::MAX,
                },
            },
            HostMsg::Shot {
                from: MemberIdx(0),
                aim: Aim {
                    kind: u8::MAX,
                    arg: 0,
                },
            },
            HostMsg::Busy(vec![]),
            HostMsg::Busy(
                (0..MAX_MEMBERS as u8)
                    .map(|m| (MemberIdx(m), u8::MAX - m))
                    .collect(),
            ),
            HostMsg::ProfileJoin(None),
            HostMsg::ProfileJoin(Some(join_code(MAX_JOIN_CODE_CHARS))),
            HostMsg::MemberInvite(None),
            HostMsg::MemberInvite(Some(join_code(MAX_JOIN_CODE_CHARS))),
            HostMsg::Delays(vec![]),
            HostMsg::Delays(
                (0..MAX_MEMBERS as u8)
                    .map(|m| (MemberIdx(m), delay(u16::from(m) * 7, Some(latency::MAX_MS))))
                    .collect(),
            ),
        ]
    }

    /// Messages that came with `audiomosh/23`.
    fn felt_guest_msgs() -> Vec<GuestMsg> {
        vec![
            GuestMsg::SayFelt(Words::new("so good").unwrap(), Feeling::Excited),
            GuestMsg::SayFelt(Words::new("hm").unwrap(), Feeling::Plain),
            GuestMsg::Looks(Looks::new(
                StageMark::PartyHat,
                None,
                Temperament::default(),
                Tint::default(),
                Laser::default(),
            )),
            GuestMsg::Looks(Looks::default()),
            GuestMsg::Looks(Looks::from_bytes(vec![UNSET; MAX_LOOKS]).unwrap()),
        ]
    }

    fn felt_host_msgs() -> Vec<HostMsg> {
        let looks = Looks::new(
            StageMark::Moon,
            None,
            Temperament::default(),
            Tint::default(),
            Laser::default(),
        );
        vec![
            HostMsg::SaidFelt {
                id: 7,
                from: MemberIdx(2),
                words: Words::new("so good").unwrap(),
                feeling: Feeling::Weird,
            },
            HostMsg::SaidFelt {
                id: MAX_COUNT,
                from: MemberIdx(0),
                words: Words::new("hm").unwrap(),
                feeling: Feeling::Plain,
            },
            HostMsg::Looks(vec![]),
            HostMsg::Looks(vec![(MemberIdx(0), looks.clone()), (MemberIdx(3), looks)]),
            HostMsg::Looks(
                (0..MAX_MEMBERS as u8)
                    .map(|i| (MemberIdx(i), Looks::default()))
                    .collect(),
            ),
        ]
    }

    /// `state` as a reader gets it from a host before `/38`: locked, and set by nobody.
    fn as_before_38(state: &RoomState) -> RoomState {
        RoomState {
            mode_locked: true,
            mode_by: None,
            ..state.clone()
        }
    }

    /// `msg` as a reader gets it from a host before `/38`.
    fn from_an_older_host(msg: &HostMsg) -> HostMsg {
        match msg {
            HostMsg::Welcome { you, state } => HostMsg::Welcome {
                you: *you,
                state: as_before_38(state),
            },
            HostMsg::State(state) => HostMsg::State(as_before_38(state)),
            other => other.clone(),
        }
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// One message of every variant 0.4.0 knows, and its postcard bytes. A peer on
    /// `audiomosh/20` reads exactly these bytes, so reordering or changing an old variant, or
    /// anything inside it, fails here. A new variant goes last, behind [`Message::since`].
    fn golden_guest() -> Vec<(GuestMsg, &'static str)> {
        use crate::chatter::Reaction;
        vec![
            (
                GuestMsg::Hello {
                    invite: invite(),
                    name: "ann".into(),
                    addr: relay(),
                    avatar: Avatar::default(),
                    listen_only: false,
                    pass: None,
                },
                "000707070707070707070707070707070703616e6e011668747470733a2f2f72656c61792e6578616d706c652f01007f000001d1220001010001000000",
            ),
            (GuestMsg::Intent(Intent::Skip(3)), "010703"),
            (GuestMsg::Subscribe(vec![key(1, 2)]), "02010102"),
            (GuestMsg::Bye, "03"),
            (GuestMsg::Probe, "04"),
            (
                GuestMsg::Playing(
                    SourceId(1),
                    Some(Playing {
                        title: "Song".into(),
                        artist: String::new(),
                        art: None,
                        paused: true,
                    }),
                ),
                "05010104536f6e67000001",
            ),
            (GuestMsg::Love(Play::Queued { entry: 1 }), "060001"),
            (GuestMsg::Press(key(1, 2), MediaAction::Next), "07010200"),
            (GuestMsg::Answer(7, MediaResult::Done), "080700"),
            (GuestMsg::Say(Say::React(Reaction::Alien)), "090300"),
            (GuestMsg::LovesCurrent(None), "0a00"),
        ]
    }

    fn golden_host() -> Vec<(HostMsg, &'static str)> {
        use crate::chatter::Reaction;
        let mut state = RoomState::default();
        join(
            &mut state,
            PeerId([1; 32]),
            "ann".into(),
            PeerAddr::default(),
        )
        .unwrap();
        vec![
            (
                HostMsg::Welcome {
                    you: MemberIdx(0),
                    state: state.clone(),
                },
                "000000000000000000000000000000000000010000000100010101010101010101010101010101010101010101010101010101010101010103616e6e0000000000000001010001000000000000000000000100",
            ),
            (
                HostMsg::State(state),
                "0100000000000000000000000000000000010000000100010101010101010101010101010101010101010101010101010101010101010103616e6e0000000000000001010001000000000000000000000100",
            ),
            (HostMsg::Rejected(Reject::RoomFull), "0200"),
            (HostMsg::Kicked, "03"),
            (HostMsg::Knocking, "04"),
            (HostMsg::Claim { term: 5 }, "0505"),
            (HostMsg::Ended, "06"),
            (HostMsg::Playing(key(1, 0), None), "07010000"),
            (
                HostMsg::Loved {
                    by: MemberIdx(2),
                    play: Play::Queued { entry: 3 },
                },
                "08020003",
            ),
            (
                HostMsg::Press {
                    id: 1,
                    from: MemberIdx(2),
                    source: SourceId(0),
                    action: MediaAction::PlayPause,
                },
                "0901020002",
            ),
            (
                HostMsg::Answer {
                    key: key(1, 0),
                    action: MediaAction::Next,
                    result: MediaResult::TooFast,
                },
                "0a01000004",
            ),
            (
                HostMsg::Said(Said {
                    id: 4,
                    from: MemberIdx(1),
                    say: Say::React(Reaction::Ufo),
                }),
                "0b04010301",
            ),
        ]
    }

    #[test]
    fn every_message_0_4_0_knows_keeps_its_bytes() {
        fn check<T: Message + std::fmt::Debug>(golden: Vec<(T, &str)>, first_new: T) {
            // The first byte is the variant's index: the list holds one of each, in order, and
            // the first variant 0.4.0 lacks comes right after them.
            let v20 = Peer::from(Version::V20);
            for (i, (m, want)) in golden.iter().enumerate() {
                assert_eq!(hex(&m.body_for(v20)), *want, "{m:?}");
                assert_eq!(want[..2], format!("{i:02x}"), "{m:?}");
                assert_eq!(m.since(), Version::V20, "{m:?}");
            }
            let tag = postcard::to_stdvec(&first_new).unwrap()[0];
            assert_eq!(usize::from(tag), golden.len(), "{first_new:?}");
            assert_eq!(first_new.since(), Version::V21);
        }
        check(golden_guest(), GuestMsg::Progress(SourceId(0), None));
        check(golden_host(), HostMsg::Progress(key(0, 0), None));
    }

    fn roundtrip<T: Message + Clone + PartialEq + std::fmt::Debug>(msgs: Vec<T>) {
        for m in msgs {
            let frame = encode_frame(&m);
            let mut d = FrameDecoder::<T>::new();
            for b in &frame {
                assert_eq!(d.next_msg().unwrap(), None);
                d.push(&[*b]);
            }
            assert_eq!(d.next_msg().unwrap(), Some(m.clone()));
            assert_eq!(d.next_msg().unwrap(), None);

            let mut d = FrameDecoder::<T>::new();
            d.push(&[frame.clone(), frame].concat());
            assert_eq!(d.next_msg().unwrap(), Some(m.clone()));
            assert_eq!(d.next_msg().unwrap(), Some(m));
            assert_eq!(d.next_msg().unwrap(), None);
        }
    }

    #[test]
    fn every_guest_message_round_trips() {
        roundtrip(guest_msgs());
        roundtrip(felt_guest_msgs());
    }

    #[test]
    fn every_host_message_round_trips() {
        roundtrip(host_msgs());
        roundtrip(felt_host_msgs());
    }

    /// The variants of `audiomosh/23` come right after `Progress`, in this order, with these
    /// bytes: a feeling is one byte and looks are a length and their bytes.
    #[test]
    fn the_felt_and_looks_messages_are_pinned() {
        let words = || Words::new("hi").unwrap();
        let looks = Looks::from_bytes(vec![255, 4, 0]).unwrap();
        let pinned_guest = [
            (
                GuestMsg::SayFelt(words(), Feeling::Smug),
                "0c026869".to_owned() + "03",
            ),
            (GuestMsg::Looks(looks.clone()), "0d03ff0400".to_owned()),
        ];
        for (m, want) in pinned_guest {
            assert_eq!(hex(&postcard::to_stdvec(&m).unwrap()), want, "{m:?}");
            assert_eq!(m.since(), Version::V23, "{m:?}");
        }
        let pinned_host = [
            (
                HostMsg::SaidFelt {
                    id: 4,
                    from: MemberIdx(1),
                    words: words(),
                    feeling: Feeling::Wholesome,
                },
                "0d0401026869".to_owned() + "05",
            ),
            (
                HostMsg::Looks(vec![(MemberIdx(2), looks)]),
                "0e010203ff0400".to_owned(),
            ),
        ];
        for (m, want) in pinned_host {
            assert_eq!(hex(&postcard::to_stdvec(&m).unwrap()), want, "{m:?}");
            assert_eq!(m.since(), Version::V23, "{m:?}");
        }
        // Each is the variant right after the last one `audiomosh/22` knows.
        assert_eq!(
            postcard::to_stdvec(&GuestMsg::Progress(SourceId(0), None)).unwrap()[0],
            0x0b
        );
        assert_eq!(
            postcard::to_stdvec(&HostMsg::Progress(key(0, 0), None)).unwrap()[0],
            0x0c
        );
    }

    /// A connection on `/20`, `/21` or `/22` is sent the plain bubble where felt words would go,
    /// and never a looks table, and a peer that sends either on one broke the protocol.
    #[test]
    fn an_older_peer_gets_felt_words_as_plain_ones_and_never_looks() {
        let words = Words::new("so good").unwrap();
        let felt = GuestMsg::SayFelt(words.clone(), Feeling::Excited);
        let plain = GuestMsg::Say(Say::Typed(words.clone()));
        let said = HostMsg::SaidFelt {
            id: 7,
            from: MemberIdx(2),
            words: words.clone(),
            feeling: Feeling::Excited,
        };
        let was = HostMsg::Said(Said {
            id: 7,
            from: MemberIdx(2),
            say: Say::Typed(words),
        });
        for v in [Version::V20, Version::V21, Version::V22] {
            assert_eq!(
                encode_frame_for(&felt, v),
                Some(encode_frame(&plain)),
                "{v:?}"
            );
            assert_eq!(
                encode_frame_for(&said, v),
                Some(encode_frame(&was)),
                "{v:?}"
            );
            for m in felt_guest_msgs()
                .into_iter()
                .filter(|m| matches!(m, GuestMsg::Looks(_)))
            {
                assert_eq!(encode_frame_for(&m, v), None, "{v:?}");
            }
            for m in felt_host_msgs()
                .into_iter()
                .filter(|m| matches!(m, HostMsg::Looks(_)))
            {
                assert_eq!(encode_frame_for(&m, v), None, "{v:?}");
            }
            // The old reader takes the stand-in and refuses the real thing.
            let mut d = FrameDecoder::<HostMsg>::speaking(v);
            d.push(&encode_frame_for(&said, v).unwrap());
            assert_eq!(d.next_msg(), Ok(Some(was.clone())));
            for m in [&said, &HostMsg::Looks(vec![])] {
                let mut d = FrameDecoder::<HostMsg>::speaking(v);
                d.push(&encode_frame(m));
                assert_eq!(d.next_msg(), Err(WireError::TooNew), "{v:?} {m:?}");
            }
            for m in [&felt, &GuestMsg::Looks(Looks::default())] {
                let mut d = FrameDecoder::<GuestMsg>::speaking(v);
                d.push(&encode_frame(m));
                assert_eq!(d.next_msg(), Err(WireError::TooNew), "{v:?} {m:?}");
            }
        }
        // A /23 connection takes them as they are.
        for m in felt_guest_msgs() {
            assert_eq!(encode_frame_for(&m, Version::V23), Some(encode_frame(&m)));
        }
        for m in felt_host_msgs() {
            assert_eq!(encode_frame_for(&m, Version::V23), Some(encode_frame(&m)));
        }
        // What an older version knows has no stand-in and goes as it always did.
        for m in guest_msgs() {
            assert_eq!(m.older(), None, "{m:?}");
        }
        for m in host_msgs() {
            assert_eq!(m.older(), None, "{m:?}");
        }
    }

    /// A feeling byte this build lacks reads as plain, so a newer build never fails a frame.
    #[test]
    fn a_feeling_byte_no_build_knows_reads_as_plain() {
        let msg = GuestMsg::SayFelt(Words::new("hi").unwrap(), Feeling::Smug);
        let mut body = postcard::to_stdvec(&msg).unwrap();
        for byte in [7, 8, 100, 255] {
            *body.last_mut().unwrap() = byte;
            let mut frame = (body.len() as u32).to_le_bytes().to_vec();
            frame.extend_from_slice(&body);
            let mut d = FrameDecoder::<GuestMsg>::new();
            d.push(&frame);
            assert_eq!(
                d.next_msg(),
                Ok(Some(GuestMsg::SayFelt(
                    Words::new("hi").unwrap(),
                    Feeling::Plain
                ))),
                "{byte}"
            );
        }
        for f in Feeling::ALL {
            assert_eq!(Feeling::from_byte(f as u8), f);
        }
    }

    #[test]
    fn looks_over_their_limits_fail_the_frame() {
        let long = |n: usize| {
            // The variant, then the looks as a length and their bytes, written by hand.
            let mut body = vec![0x0d];
            body.extend(postcard::to_stdvec(&vec![UNSET; n]).unwrap());
            let mut frame = (body.len() as u32).to_le_bytes().to_vec();
            frame.extend_from_slice(&body);
            frame
        };
        for n in [MAX_LOOKS, MAX_LOOKS - 1, 0] {
            let mut d = FrameDecoder::<GuestMsg>::new();
            d.push(&long(n));
            assert!(matches!(d.next_msg(), Ok(Some(GuestMsg::Looks(_)))), "{n}");
        }
        for n in [MAX_LOOKS + 1, 200, 5_000] {
            let mut d = FrameDecoder::<GuestMsg>::new();
            d.push(&long(n));
            assert!(matches!(d.next_msg(), Err(WireError::Limit(_))), "{n}");
        }
        // A table holds at most one entry per possible member, and each entry's looks hold the limit.
        let entry = |n: usize| (MemberIdx(0), Looks::from_bytes(vec![UNSET; n]).unwrap());
        let table = |n: usize| HostMsg::Looks((0..n).map(|_| entry(3)).collect());
        rejected(&table(MAX_MEMBERS + 1));
        assert!(table(MAX_MEMBERS).validate().is_ok());
        let fat = HostMsg::Looks(vec![(
            MemberIdx(1),
            Looks::unchecked(vec![0; MAX_LOOKS + 1]),
        )]);
        rejected(&fat);
        rejected(&GuestMsg::Looks(Looks::unchecked(vec![0; MAX_LOOKS + 1])));
    }

    #[test]
    fn oversized_declared_length_is_rejected_before_the_body_arrives() {
        let mut d = FrameDecoder::<GuestMsg>::new();
        d.push(&(MAX_CONTROL_FRAME as u32 + 1).to_le_bytes());
        assert_eq!(
            d.next_msg(),
            Err(WireError::FrameTooLarge(MAX_CONTROL_FRAME + 1))
        );
        assert_eq!(d.next_msg(), Err(WireError::Poisoned));
        d.push(&encode_frame(&GuestMsg::Bye));
        assert_eq!(d.next_msg(), Err(WireError::Poisoned));
        let mut d = FrameDecoder::<GuestMsg>::new();
        d.push(&u32::MAX.to_le_bytes());
        assert!(matches!(d.next_msg(), Err(WireError::FrameTooLarge(_))));
    }

    #[test]
    fn garbage_and_trailing_bytes_are_rejected() {
        let mut d = FrameDecoder::<GuestMsg>::new();
        d.push(&[2, 0, 0, 0, 0xff, 0xff]);
        assert!(matches!(d.next_msg(), Err(WireError::Decode(_))));
        let mut body = postcard::to_stdvec(&GuestMsg::Bye).unwrap();
        body.push(0);
        let mut d = FrameDecoder::<GuestMsg>::new();
        d.push(&(body.len() as u32).to_le_bytes());
        d.push(&body);
        assert_eq!(d.next_msg(), Err(WireError::Trailing));
    }

    fn rejected<T: Message + std::fmt::Debug>(msg: &T) {
        let mut d = FrameDecoder::<T>::new();
        d.push(&encode_frame(msg));
        assert!(matches!(d.next_msg(), Err(WireError::Limit(_))), "{msg:?}");
    }

    #[test]
    fn over_limit_guest_messages_are_rejected() {
        let long = |n| "x".repeat(n);
        rejected(&GuestMsg::Intent(Intent::Publish(
            SourceId(0),
            info(&long(65)),
        )));
        rejected(&GuestMsg::Intent(Intent::Publish(SourceId(0), info(""))));
        rejected(&GuestMsg::Intent(Intent::Enqueue {
            title: long(129),
            duration_ms: None,
        }));
        rejected(&GuestMsg::Intent(Intent::Publish(
            SourceId(0),
            info("mu\u{202E}sic"),
        )));
        rejected(&GuestMsg::Intent(Intent::Enqueue {
            title: "song\u{0}".into(),
            duration_ms: None,
        }));
        rejected(&GuestMsg::Intent(Intent::SetMode(ModeKind::RoundRobin {
            turn_ms: 5,
        })));
        for n in [0, MAX_REPEAT + 1, u8::MAX] {
            rejected(&GuestMsg::Intent(Intent::SetRepeat {
                id: 1,
                repeat: Repeat::Times(n),
            }));
        }
        let fx = |speed, bass_db, reverb| Effects {
            speed,
            pitch: None,
            bass_db,
            reverb,
        };
        for effects in [
            fx(*SPEEDS.start() - 1, 0, 0),
            fx(*SPEEDS.end() + 1, 0, 0),
            fx(0, 0, 0),
            fx(u16::MAX, 0, 0),
            fx(100, MAX_BASS_DB + 1, 0),
            fx(100, 0, MAX_REVERB + 1),
            Effects {
                pitch: Some(MAX_PITCH as i8 + 1),
                ..Effects::NONE
            },
            Effects {
                pitch: Some(-(MAX_PITCH as i8) - 1),
                ..Effects::NONE
            },
        ] {
            rejected(&GuestMsg::Intent(Intent::SetEffects { id: 1, effects }));
        }
        rejected(&GuestMsg::Subscribe(vec![key(0, 0); MAX_SUBSCRIPTIONS + 1]));
        let hello = |addr| GuestMsg::Hello {
            invite: invite(),
            name: "ann".into(),
            addr,
            avatar: Avatar::default(),
            listen_only: false,
            pass: None,
        };
        let mut wide = relay();
        wide.direct = vec![wide.direct[0]; MAX_DIRECT_ADDRS + 1];
        rejected(&hello(wide));
        let mut control = relay();
        control.relay = Some("https://relay\n.example/".into());
        rejected(&hello(control));
    }

    #[test]
    fn playing_over_its_limits_is_refused_both_ways() {
        let bad = |f: fn(&mut Playing)| {
            let mut p = song();
            f(&mut p);
            p
        };
        let cases = [
            bad(|p| p.title = "x".repeat(129)),
            bad(|p| p.title = String::new()),
            bad(|p| p.title = "a\u{202E}b".into()),
            bad(|p| p.artist = "x".repeat(129)),
            bad(|p| p.artist = "a\nb".into()),
            bad(|p| p.art = Some(crate::playing::Art(b"https://i.scdn.co/image/x".to_vec()))),
            bad(|p| p.art = Some(crate::playing::Art(b"/home/ada/cover.jpg".to_vec()))),
            bad(|p| {
                p.art = Some(crate::playing::Art(crate::playing::test_jpeg(
                    0xC0, 256, 256, 3,
                )))
            }),
            bad(|p| p.art = Some(crate::playing::Art(vec![0xFF; 30_000]))),
        ];
        for p in cases {
            rejected(&GuestMsg::Playing(SourceId(0), Some(p.clone())));
            rejected(&HostMsg::Playing(key(0, 0), Some(p)));
        }
    }

    /// The paused flag is the song's last byte and the frame's. Postcard reads a `bool` only as 0
    /// or 1, so a peer cannot slip any other value past the boundary.
    #[test]
    fn a_paused_flag_that_is_not_0_or_1_fails_the_frame_both_ways() {
        let paused = Playing {
            paused: true,
            ..song()
        };
        fn flipped<T: Message + std::fmt::Debug>(msg: &T) {
            let mut frame = encode_frame(msg);
            assert_eq!(frame.last(), Some(&1), "{msg:?}");
            for bad in [2, 0x80, 0xFF] {
                *frame.last_mut().unwrap() = bad;
                let mut d = FrameDecoder::<T>::new();
                d.push(&frame);
                assert!(matches!(d.next_msg(), Err(WireError::Decode(_))), "{bad}");
            }
        }
        flipped(&GuestMsg::Playing(SourceId(0), Some(paused.clone())));
        flipped(&HostMsg::Playing(key(0, 0), Some(paused)));
    }

    #[test]
    fn progress_over_its_limits_is_refused_both_ways() {
        let p = |at_ms, length_ms| Progress {
            at_ms,
            length_ms,
            paused: false,
        };
        for bad in [
            p(0, 0),
            p(1, 0),
            p(0, progress::MAX_LENGTH_MS + 1),
            p(0, u32::MAX),
            p(201, 200),
            p(u32::MAX, progress::MAX_LENGTH_MS),
        ] {
            rejected(&GuestMsg::Progress(SourceId(0), Some(bad)));
            rejected(&HostMsg::Progress(key(0, 0), Some(bad)));
        }
        // The paused flag is the frame's last byte, and only 0 or 1 decodes.
        let paused = Progress {
            paused: true,
            ..progress()
        };
        fn flipped<T: Message + std::fmt::Debug>(msg: &T) {
            let mut frame = encode_frame(msg);
            assert_eq!(frame.last(), Some(&1), "{msg:?}");
            for bad in [2, 0x80, 0xFF] {
                *frame.last_mut().unwrap() = bad;
                let mut d = FrameDecoder::<T>::new();
                d.push(&frame);
                assert!(matches!(d.next_msg(), Err(WireError::Decode(_))), "{bad}");
            }
        }
        flipped(&GuestMsg::Progress(SourceId(0), Some(paused)));
        flipped(&HostMsg::Progress(key(0, 0), Some(paused)));
    }

    #[test]
    fn each_alpn_names_its_version_and_the_newest_comes_first() {
        let alpns = [
            b"audiomosh/38".as_slice(),
            b"audiomosh/36",
            b"audiomosh/35",
            b"audiomosh/32",
            b"audiomosh/31",
            b"audiomosh/30",
            b"audiomosh/29",
            b"audiomosh/28",
            b"audiomosh/27",
            b"audiomosh/26",
            b"audiomosh/25",
            b"audiomosh/24",
            b"audiomosh/23",
            b"audiomosh/22",
            b"audiomosh/21",
            b"audiomosh/20",
        ];
        assert_eq!(ALPNS, alpns);
        assert_eq!(Version::from_alpn(ALPN), Some(Version::NEWEST));
        assert_eq!(Version::NEWEST, Version::V38);
        assert_eq!(Version::from_alpn(ALPN), Some(Version::V38));
        assert_eq!(Version::from_alpn(ALPN_36), Some(Version::V36));
        assert_eq!(Version::from_alpn(ALPN_35), Some(Version::V35));
        assert_eq!(Version::from_alpn(ALPN_32), Some(Version::V32));
        assert_eq!(Version::from_alpn(ALPN_31), Some(Version::V31));
        assert_eq!(Version::from_alpn(ALPN_30), Some(Version::V30));
        assert_eq!(Version::from_alpn(ALPN_29), Some(Version::V29));
        assert_eq!(Version::from_alpn(ALPN_28), Some(Version::V28));
        assert_eq!(Version::from_alpn(ALPN_27), Some(Version::V27));
        assert_eq!(Version::from_alpn(ALPN_26), Some(Version::V26));
        assert_eq!(Version::from_alpn(ALPN_25), Some(Version::V25));
        assert_eq!(Version::from_alpn(ALPN_24), Some(Version::V24));
        assert_eq!(Version::from_alpn(ALPN_23), Some(Version::V23));
        assert_eq!(Version::from_alpn(ALPN_22), Some(Version::V22));
        assert_eq!(Version::from_alpn(ALPN_21), Some(Version::V21));
        assert_eq!(Version::from_alpn(ALPN_20), Some(Version::V20));
        assert!(Version::V20 < Version::V21 && Version::V21 < Version::V22);
        assert!(Version::V22 < Version::V23 && Version::V23 < Version::V24);
        assert!(
            Version::V24 < Version::V25
                && Version::V25 < Version::V26
                && Version::V26 < Version::V27
                && Version::V27 < Version::V28
                && Version::V28 < Version::V29
                && Version::V29 < Version::V30
                && Version::V30 < Version::V31
                && Version::V31 < Version::V32
                && Version::V32 < Version::V35
                && Version::V35 < Version::V36
                && Version::V36 < Version::V38
        );
        for alpn in ALPNS {
            let number = std::str::from_utf8(&alpn[b"audiomosh/".len()..]).unwrap();
            assert_eq!(
                Version::from_alpn(alpn).unwrap().number().to_string(),
                number
            );
        }
        for other in [
            &b"audiomosh/19"[..],
            b"audiomosh/33",
            b"audiomosh/34",
            b"audiomosh/37",
            b"audiomosh/2",
            b"",
        ] {
            assert_eq!(Version::from_alpn(other), None);
        }
    }

    /// The messages `audiomosh/25` adds come after `Looks` in each enum, and these are their
    /// bytes. A connection on `/24` or older never carries one.
    #[test]
    fn the_lasers_messages_keep_their_bytes_and_skip_older_connections() {
        let guest = [
            (GuestMsg::Busy(Some(1)), "0e0101"),
            (GuestMsg::Busy(None), "0e00"),
        ];
        let host = [
            (
                HostMsg::Shot {
                    from: MemberIdx(2),
                    aim: Aim { kind: 6, arg: 42 },
                },
                "0f02062a",
            ),
            (
                HostMsg::Shot {
                    from: MemberIdx(1),
                    aim: Aim {
                        kind: 7,
                        arg: 0x03ff,
                    },
                },
                "0f0107ff07",
            ),
            (
                HostMsg::Busy(vec![(MemberIdx(1), 1), (MemberIdx(3), 2)]),
                "100201010302",
            ),
        ];
        fn check<T: Message + std::fmt::Debug>(m: &T, want: &str) {
            assert_eq!(hex(&postcard::to_stdvec(m).unwrap()), want, "{m:?}");
            assert_eq!(m.since(), Version::V25, "{m:?}");
            for old in [
                Version::V20,
                Version::V21,
                Version::V22,
                Version::V23,
                Version::V24,
            ] {
                assert_eq!(encode_frame_for(m, old), None, "{m:?} on {old:?}");
            }
            for new in spoken(Version::V25..) {
                assert_eq!(
                    encode_frame_for(m, new),
                    Some(encode_frame(m)),
                    "{m:?} on {new:?}"
                );
            }
        }
        for (m, want) in &guest {
            check(m, want);
            let mut d = FrameDecoder::<GuestMsg>::speaking(Version::V24);
            d.push(&encode_frame(m));
            assert_eq!(d.next_msg(), Err(WireError::TooNew), "{m:?}");
        }
        for (m, want) in &host {
            check(m, want);
            let mut d = FrameDecoder::<HostMsg>::speaking(Version::V24);
            d.push(&encode_frame(m));
            assert_eq!(d.next_msg(), Err(WireError::TooNew), "{m:?}");
        }
    }

    /// A code of `chars` characters in all.
    fn join_code(chars: usize) -> ProfileJoinCode {
        ProfileJoinCode::new(format!("mosh2{}", "a".repeat(chars - 5))).unwrap()
    }

    /// The join code came after `Delays` in `HostMsg`, so every older message keeps its bytes, and a
    /// connection before `/35` neither sends nor reads it.
    #[test]
    fn the_profile_join_keeps_its_bytes_and_needs_35() {
        let code = HostMsg::ProfileJoin(Some(join_code(7)));
        let none = HostMsg::ProfileJoin(None);
        assert_eq!(
            hex(&postcard::to_stdvec(&code).unwrap()),
            "1301076d6f7368326161"
        );
        assert_eq!(hex(&postcard::to_stdvec(&none).unwrap()), "1300");
        assert_eq!(
            postcard::to_stdvec(&HostMsg::Delays(vec![])).unwrap(),
            [18, 0]
        );
        needs(Version::V35, &[code, none]);
    }

    /// The member invite code goes last in `HostMsg`, so every older message keeps its bytes, and a
    /// connection before `/36` neither sends nor reads it.
    #[test]
    fn the_member_invite_goes_last_and_needs_36() {
        let code = HostMsg::MemberInvite(Some(join_code(7)));
        let none = HostMsg::MemberInvite(None);
        assert_eq!(
            hex(&postcard::to_stdvec(&code).unwrap()),
            "1401076d6f7368326161"
        );
        assert_eq!(hex(&postcard::to_stdvec(&none).unwrap()), "1400");
        needs(Version::V36, &[code, none]);
    }

    /// A message that came with `first`: an older connection is neither sent it nor reads it.
    fn needs(first: Version, msgs: &[HostMsg]) {
        for m in msgs {
            assert_eq!(m.since(), first, "{m:?}");
            assert_eq!(m.older(), None, "{m:?}");
            for old in spoken(..first) {
                assert_eq!(encode_frame_for(m, old), None, "{m:?} on {old:?}");
                let mut d = FrameDecoder::<HostMsg>::speaking(old);
                d.push(&encode_frame(m));
                assert_eq!(d.next_msg(), Err(WireError::TooNew), "{m:?} on {old:?}");
            }
            for new in spoken(first..) {
                assert_eq!(
                    encode_frame_for(m, new),
                    Some(encode_frame(m)),
                    "{m:?} on {new:?}"
                );
                let mut d = FrameDecoder::<HostMsg>::speaking(new);
                d.push(&encode_frame(m));
                assert_eq!(d.next_msg(), Ok(Some(m.clone())), "{m:?} on {new:?}");
            }
        }
    }

    #[test]
    fn a_join_code_outside_the_limits_is_refused_and_none_ever_prints() {
        for bad in [
            String::new(),
            "mosh2".into(),
            "mosh1aa".into(),
            "MOSH2AA".into(),
            "mosh2a a".into(),
            "mosh2a1".into(),
            "audiomosh://join/mosh2aa".into(),
            format!("mosh2{}", "a".repeat(MAX_JOIN_CODE_CHARS - 4)),
        ] {
            assert!(ProfileJoinCode::new(bad.clone()).is_err(), "{bad}");
            rejected(&HostMsg::ProfileJoin(Some(ProfileJoinCode(bad.clone()))));
            rejected(&HostMsg::MemberInvite(Some(ProfileJoinCode(bad))));
        }
        let longest = join_code(MAX_JOIN_CODE_CHARS);
        for (msg, printed) in [
            (
                HostMsg::ProfileJoin(Some(longest.clone())),
                "ProfileJoin(Some(ProfileJoinCode(..)))",
            ),
            (
                HostMsg::MemberInvite(Some(longest)),
                "MemberInvite(Some(ProfileJoinCode(..)))",
            ),
        ] {
            assert!(msg.validate().is_ok());
            assert_eq!(format!("{msg:?}"), printed);
        }
    }

    fn delay(rtt_ms: u16, own_ms: Option<u16>) -> Delay {
        Delay { rtt_ms, own_ms }
    }

    /// The latency messages go last in their enums, so every older message keeps its bytes, and a
    /// connection before `/30` neither sends nor reads them.
    #[test]
    fn the_latency_messages_go_last_and_need_30() {
        let own = GuestMsg::OwnDelay(300);
        let table = HostMsg::Delays(vec![
            (MemberIdx(1), delay(40, Some(260))),
            (MemberIdx(3), delay(9, None)),
        ]);
        assert_eq!(hex(&postcard::to_stdvec(&own).unwrap()), "0fac02");
        assert_eq!(
            hex(&postcard::to_stdvec(&table).unwrap()),
            "12020128018402030900"
        );
        assert_eq!(postcard::to_stdvec(&GuestMsg::Busy(None)).unwrap(), [14, 0]);
        fn check<T: Message + std::fmt::Debug + PartialEq>(m: &T) {
            assert_eq!(m.since(), Version::V30, "{m:?}");
            assert_eq!(m.older(), None, "{m:?}");
            for old in spoken(..Version::V30) {
                assert_eq!(encode_frame_for(m, old), None, "{m:?} on {old:?}");
                let mut d = FrameDecoder::<T>::speaking(old);
                d.push(&encode_frame(m));
                assert_eq!(d.next_msg(), Err(WireError::TooNew), "{m:?} on {old:?}");
            }
            assert_eq!(encode_frame_for(m, Version::V30), Some(encode_frame(m)));
            let mut d = FrameDecoder::<T>::speaking(Version::V30);
            d.push(&encode_frame(m));
            assert_eq!(d.next_msg(), Ok(Some(m.clone())), "{m:?}");
        }
        check(&own);
        check(&table);
        check(&HostMsg::Delays(vec![]));
    }

    #[test]
    fn a_delay_table_or_own_delay_outside_the_limits_is_refused() {
        let row = |m: u8| (MemberIdx(m), delay(1, None));
        rejected(&HostMsg::Delays((0..=MAX_MEMBERS as u8).map(row).collect()));
        rejected(&HostMsg::Delays(vec![row(2), row(1)]));
        rejected(&HostMsg::Delays(vec![row(1), row(1)]));
        rejected(&HostMsg::Delays(vec![(
            MemberIdx(0),
            delay(latency::MAX_MS + 1, None),
        )]));
        rejected(&HostMsg::Delays(vec![(
            MemberIdx(0),
            delay(0, Some(latency::MAX_MS + 1)),
        )]));
        rejected(&GuestMsg::OwnDelay(latency::MAX_MS + 1));
        assert!(GuestMsg::OwnDelay(latency::MAX_MS).validate().is_ok());
    }

    #[test]
    fn a_board_of_more_members_than_a_room_holds_is_refused() {
        let at_work = (0..=MAX_MEMBERS as u8).map(|m| (MemberIdx(m), 1)).collect();
        rejected(&HostMsg::Busy(at_work));
    }

    /// A connection never sends a message newer than its version, and a peer that sends one on it
    /// broke the protocol.
    #[test]
    fn a_message_newer_than_the_connection_is_never_sent_and_refused_when_read() {
        let newer = [
            encode_frame(&GuestMsg::Progress(SourceId(0), Some(progress()))),
            encode_frame(&GuestMsg::Progress(SourceId(0), None)),
        ];
        assert_eq!(
            encode_frame_for(&GuestMsg::Progress(SourceId(0), None), Version::V20),
            None
        );
        assert_eq!(
            encode_frame_for(
                &HostMsg::Progress(key(0, 0), Some(progress())),
                Version::V20
            ),
            None
        );
        assert_eq!(
            encode_frame_for(&GuestMsg::Progress(SourceId(0), None), Version::V21),
            Some(newer[1].clone())
        );
        for v in spoken(..) {
            for m in guest_msgs() {
                if matches!(m, GuestMsg::Hello { .. }) {
                    continue;
                }
                let want = (m.since() <= v).then(|| encode_frame(&m));
                assert_eq!(encode_frame_for(&m, v), want, "{v:?} {m:?}");
            }
            for m in host_msgs() {
                if matches!(m, HostMsg::Welcome { .. } | HostMsg::State(_)) {
                    continue;
                }
                let want = (m.since() <= v).then(|| encode_frame(&m));
                assert_eq!(encode_frame_for(&m, v), want, "{v:?} {m:?}");
            }
        }
        // A /20 reader takes what 0.4.0 sends, then fails for good on a newer message.
        for frame in newer {
            let mut d = FrameDecoder::<GuestMsg>::speaking(Version::V20);
            d.push(&encode_frame(&GuestMsg::Bye));
            d.push(&frame);
            assert_eq!(d.next_msg(), Ok(Some(GuestMsg::Bye)));
            assert_eq!(d.next_msg(), Err(WireError::TooNew));
            assert_eq!(d.next_msg(), Err(WireError::Poisoned));
        }
        let mut d = FrameDecoder::<HostMsg>::speaking(Version::V20);
        d.push(&encode_frame(&HostMsg::Progress(key(0, 0), None)));
        assert_eq!(d.next_msg(), Err(WireError::TooNew));
        // A /21 reader takes both.
        let mut d = FrameDecoder::<HostMsg>::speaking(Version::V21);
        let msg = HostMsg::Progress(key(0, 0), Some(progress()));
        d.push(&encode_frame(&msg));
        assert_eq!(d.next_msg(), Ok(Some(msg)));
    }

    /// The turns and their two intents go last in their enums, so every older message keeps its
    /// bytes, and a connection before `/27`, whatever its version, neither sends nor reads them.
    #[test]
    fn the_turns_messages_go_last_and_need_27() {
        let tag = |m: &GuestMsg| postcard::to_stdvec(m).unwrap()[1];
        let set = GuestMsg::Intent(Intent::SetTurns {
            rule: rule(),
            seed: 1,
        });
        // `Intent::SetAvatar`, the last intent 0.4.0 knows, is 12, and Multi's `LeaveStage` and
        // `SetSeatLevel`, from `/26`, are 13 and 14.
        assert_eq!(
            tag(&GuestMsg::Intent(Intent::SetAvatar(Avatar::default()))),
            12
        );
        assert_eq!(tag(&GuestMsg::Intent(Intent::LeaveStage(key(0, 0)))), 13);
        assert_eq!(
            (tag(&set), tag(&GuestMsg::Intent(Intent::PassTurn))),
            (15, 16)
        );
        // `SaidFelt` and `Looks`, from `/23`, came first at 13 and 14, then `Shot` and `Busy`,
        // from `/25`, at 15 and 16.
        assert_eq!(
            postcard::to_stdvec(&HostMsg::Looks(Vec::new())).unwrap(),
            [14, 0]
        );
        assert_eq!(
            postcard::to_stdvec(&HostMsg::Busy(Vec::new())).unwrap(),
            [16, 0]
        );
        let turns = HostMsg::Turns(None);
        assert_eq!(postcard::to_stdvec(&turns).unwrap(), [17, 0]);
        assert_eq!(
            postcard::to_stdvec(&HostMsg::Progress(key(0, 0), None)).unwrap()[0],
            12
        );
        for m in [set, GuestMsg::Intent(Intent::PassTurn)] {
            assert_eq!(m.since(), Version::V27, "{m:?}");
            assert_eq!(encode_frame_for(&m, Version::V27), Some(encode_frame(&m)));
            let mut d = FrameDecoder::<GuestMsg>::speaking(Version::V27);
            d.push(&encode_frame(&m));
            assert_eq!(d.next_msg(), Ok(Some(m.clone())), "{m:?}");
            for old in spoken(..Version::V27) {
                assert_eq!(encode_frame_for(&m, old), None, "{m:?}");
                let mut d = FrameDecoder::<GuestMsg>::speaking(old);
                d.push(&encode_frame(&m));
                assert_eq!(d.next_msg(), Err(WireError::TooNew), "{m:?}");
            }
        }
        for m in [HostMsg::Turns(Some(sample_turns())), HostMsg::Turns(None)] {
            assert_eq!(m.since(), Version::V27);
            assert_eq!(encode_frame_for(&m, Version::V27), Some(encode_frame(&m)));
            let mut d = FrameDecoder::<HostMsg>::speaking(Version::V27);
            d.push(&encode_frame(&m));
            assert_eq!(d.next_msg(), Ok(Some(m.clone())), "{m:?}");
            for old in spoken(..Version::V27) {
                assert_eq!(encode_frame_for(&m, old), None, "{m:?}");
                let mut d = FrameDecoder::<HostMsg>::speaking(old);
                d.push(&encode_frame(&m));
                assert_eq!(d.next_msg(), Err(WireError::TooNew), "{m:?}");
            }
        }
    }

    /// `RoomState` is the same on every version: round robin keeps its two numbers, and the turns
    /// travel in a message of their own.
    #[test]
    fn round_robin_keeps_its_bytes_and_an_older_peer_reads_the_state_a_26_host_sends() {
        let mut s = RoomState::default();
        join(&mut s, PeerId([1; 32]), "ann".into(), PeerAddr::default()).unwrap();
        join(&mut s, PeerId([2; 32]), "bo".into(), PeerAddr::default()).unwrap();
        s.mode = Mode::RoundRobin {
            turn_ms: 30_000,
            next_at_ms: 1_234_567,
        };
        s.epoch = 5;
        // The bytes of this state as they were before the turns came, and as 0.4.0 writes them.
        let v30 = Peer::from(Version::V30);
        let golden = "0100000000000000000000000000000000050000000200010101010101010101010101010101010101010101010101010101010101010103616e6e00000000000000010100010000000001020202020202020202020202020202020202020202020202020202020202020202626f00000100000000010100010000000002b0ea0187ad4b00000000000200";
        assert_eq!(hex(&HostMsg::State(s.clone()).body_for(v30)), golden);

        let roster = [(MemberIdx(0), true), (MemberIdx(1), true)];
        s.turns = Some(Box::new(Turns::new(
            TurnRule::in_turn(
                Slot::Time {
                    ms: 30_000,
                    cut: true,
                },
                &[MemberIdx(0), MemberIdx(1)],
            ),
            1,
            &roster,
            0,
        )));
        let state = HostMsg::State(s.clone());
        assert_eq!(hex(&state.body_for(v30)), golden);
        for version in spoken(..) {
            let mut d = FrameDecoder::<HostMsg>::speaking(version);
            d.push(&encode_frame_for(&state, version).unwrap());
            let Ok(Some(HostMsg::State(read))) = d.next_msg() else {
                panic!("{version:?} reads the state");
            };
            assert_eq!(read.turns, None, "the state carries no turns");
            s.turns = None;
            let want = if version < Version::V38 {
                as_before_38(&s)
            } else {
                s.clone()
            };
            assert_eq!(read, want, "{version:?}");
            s.turns = state_turns(&state);
        }
    }

    fn state_turns(m: &HostMsg) -> Option<Box<Turns>> {
        match m {
            HostMsg::State(s) => s.turns.clone(),
            _ => None,
        }
    }

    #[test]
    fn turns_over_their_limits_fail_the_frame_both_ways() {
        let block = |member, slots| Block {
            member: MemberIdx(member),
            slots,
        };
        fn with_rule(f: impl FnOnce(&mut TurnRule)) -> TurnRule {
            let mut r = rule();
            f(&mut r);
            r
        }
        let bad_rules = [
            with_rule(|r| r.sequence.blocks = vec![block(0, MAX_BLOCK_SLOTS); 8]),
            with_rule(|r| r.sequence.blocks = vec![block(0, 1); MAX_SEQUENCE_SLOTS + 1]),
            with_rule(|r| r.sequence.blocks = vec![block(0, 0)]),
            with_rule(|r| r.sequence.blocks = vec![block(0, MAX_BLOCK_SLOTS + 1)]),
            with_rule(|r| r.sequence.blocks = vec![block(MAX_MEMBERS as u8, 1)]),
            with_rule(|r| r.sequence.blocks = vec![]),
            with_rule(|r| r.sequence.each = 0),
            with_rule(|r| r.sequence.each = MAX_BLOCK_SLOTS + 1),
            with_rule(|r| {
                r.slot = Slot::Time {
                    ms: MIN_TURN_MS - 1,
                    cut: false,
                }
            }),
            with_rule(|r| {
                r.slot = Slot::Time {
                    ms: MAX_TURN_MS + 1,
                    cut: true,
                }
            }),
            with_rule(|r| r.long_song_ms = crate::turns::MIN_LONG_SONG_MS - 1),
            with_rule(|r| r.long_song_ms = crate::turns::MAX_LONG_SONG_MS + 1),
        ];
        for rule in bad_rules {
            rejected(&GuestMsg::Intent(Intent::SetTurns {
                rule: rule.clone(),
                seed: 0,
            }));
            let mut t = sample_turns();
            t.turns.rule = rule.clone();
            rejected(&HostMsg::Turns(Some(t)));
            let mut t = sample_turns();
            t.turns.next = Some(rule);
            rejected(&HostMsg::Turns(Some(t)));
        }
        let mut ok = rule();
        ok.sequence.blocks = vec![block(MAX_MEMBERS as u8 - 1, 1); MAX_SEQUENCE_SLOTS];
        ok.slot = Slot::Time {
            ms: MAX_TURN_MS,
            cut: false,
        };
        ok.long_song_ms = crate::turns::MAX_LONG_SONG_MS;
        roundtrip(vec![GuestMsg::Intent(Intent::SetTurns {
            rule: ok,
            seed: 0,
        })]);

        fn with_turns(f: impl FnOnce(&mut TurnsAt)) -> HostMsg {
            let mut t = sample_turns();
            f(&mut t);
            HostMsg::Turns(Some(t))
        }
        let played = |m: u8, slots: u8, marks: usize| Played {
            member: Some(MemberIdx(m)),
            slots,
            marks: vec![Mark::Ended; marks],
        };
        for bad in [
            with_turns(|t| t.turns.now = vec![played(0, 1, 0); MAX_SEQUENCE_SLOTS + 1]),
            with_turns(|t| t.turns.now[1].slots = 0),
            with_turns(|t| t.turns.now[1].slots = MAX_BLOCK_SLOTS + 1),
            with_turns(|t| t.turns.now[1] = played(0, 1, 2)),
            with_turns(|t| t.turns.now[1] = played(MAX_MEMBERS as u8, 1, 0)),
            with_turns(|t| t.turns.at = 4),
            with_turns(|t| t.turns.past = vec![t.turns.now.clone(); MAX_PAST_ROUNDS + 1]),
            with_turns(|t| t.turns.past[0][0].marks = vec![Mark::Cut; 3]),
            with_turns(|t| t.turns.past[0][0].member = Some(MemberIdx(200))),
            with_turns(|t| t.turns.round = 0),
            with_turns(|t| t.turns.phase = Phase::Songs { since_ms: 0 }),
            with_turns(|t| t.turns.now[0].marks = vec![Mark::Ended; 3]),
            with_turns(|t| t.ran_ms = MAX_RAN_MS + 1),
            with_turns(|t| {
                t.turns.phase = Phase::Idle;
                t.ran_ms = 1;
            }),
        ] {
            rejected(&bad);
        }
        let mut idle = sample_turns();
        idle.turns.phase = Phase::Idle;
        idle.ran_ms = 0;
        roundtrip(vec![HostMsg::Turns(Some(idle))]);
    }

    #[test]
    fn the_largest_turns_stay_far_under_a_frame() {
        let blocks: Vec<Played> = (0..MAX_SEQUENCE_SLOTS)
            .map(|i| Played {
                member: Some(MemberIdx((i % MAX_MEMBERS) as u8)),
                slots: 1,
                marks: vec![Mark::Dropped],
            })
            .collect();
        let rule = TurnRule {
            sequence: Sequence {
                blocks: blocks
                    .iter()
                    .map(|p| Block {
                        member: p.member.unwrap(),
                        slots: 1,
                    })
                    .collect(),
                follows: None,
                each: MAX_BLOCK_SLOTS,
                shuffle: true,
            },
            slot: Slot::Time {
                ms: MAX_TURN_MS,
                cut: false,
            },
            long_song_ms: crate::turns::MAX_LONG_SONG_MS,
        };
        let msg = HostMsg::Turns(Some(TurnsAt {
            turns: Turns {
                rule: rule.clone(),
                next: Some(rule),
                seed: u64::MAX,
                round: crate::turns::MAX_ROUND,
                now: {
                    let mut now = blocks.clone();
                    now[MAX_SEQUENCE_SLOTS - 1].marks.clear();
                    now
                },
                at: (MAX_SEQUENCE_SLOTS - 1) as u8,
                past: vec![blocks; MAX_PAST_ROUNDS],
                phase: Phase::Finishing {
                    since_ms: u64::MAX,
                    skipped: true,
                },
            },
            ran_ms: MAX_RAN_MS,
        }));
        let frame = encode_frame(&msg);
        assert!(frame.len() < 4 * 1024, "{} bytes", frame.len());
        roundtrip(vec![msg]);
    }

    #[test]
    fn a_peer_before_24_gets_no_vote_or_elected_stage_for_a_queue_that_has_not_started() {
        let mut s = RoomState::default();
        for i in 0..3u8 {
            join(
                &mut s,
                PeerId([i + 1; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        let go = |s: &mut RoomState, who: u8, i: Intent| {
            crate::room::apply(s, MemberIdx(who), i, 0).unwrap();
        };
        let queue = key(1, SourceId::QUEUE.0);
        go(&mut s, 0, Intent::Publish(SourceId(0), info("music")));
        let song = Intent::Enqueue {
            title: "a".into(),
            duration_ms: None,
        };
        go(&mut s, 1, song);
        go(&mut s, 0, Intent::SetMode(ModeKind::Elected));
        for (voter, target) in [(0, queue), (1, queue), (2, key(0, 0))] {
            go(&mut s, voter, Intent::Vote(Some(target)));
        }
        assert_eq!(s.first_seat(), Some(queue));
        let read = |s: &RoomState, version| {
            let mut d = FrameDecoder::<HostMsg>::speaking(version);
            d.push(&encode_frame_for(&HostMsg::State(s.clone()), version).unwrap());
            match d.next_msg() {
                Ok(Some(HostMsg::State(state))) => state,
                other => panic!("{other:?}"),
            }
        };
        for v in spoken(Version::V24..) {
            let want = if v < Version::V38 {
                as_before_38(&s)
            } else {
                s.clone()
            };
            assert_eq!(read(&s, v), want, "a peer on {v:?} gets it all");
        }

        let old = read(&s, Version::V20);
        for v in [Version::V21, Version::V22, Version::V23] {
            assert_eq!(read(&s, v), old, "a dev build on {v:?} gets 0.4.0's view");
        }
        // Before /24, a reader refuses a vote for an unpublished stream, and an Elected stage on one.
        assert!(
            old.members
                .values()
                .all(|m| m.vote.is_none_or(|k| old.is_published(k)))
        );
        assert_eq!(
            old.first_seat(),
            None,
            "an empty stage until the queue starts"
        );
        let vote = |s: &RoomState, m: u8| s.members[&MemberIdx(m)].vote;
        assert_eq!((vote(&old, 0), vote(&old, 1)), (None, None));
        assert_eq!(
            vote(&old, 2),
            Some(key(0, 0)),
            "a vote for a live share stays"
        );

        go(&mut s, 1, Intent::Publish(SourceId::QUEUE, info("queue")));
        for v in [Version::V20, Version::V21, Version::V22, Version::V23] {
            assert_eq!(read(&s, v), as_before_38(&s));
        }
        let welcome = HostMsg::Welcome {
            you: MemberIdx(2),
            state: s.clone(),
        };
        assert!(matches!(
            welcome.for_version(Version::V20),
            Cow::Borrowed(_)
        ));
    }

    /// `/20` to `/23` refuse a stage on a queue its owner has not started, except in Open mode
    /// (`old_rules`), and `/24` only adds Elected to that, so a peer before `/27` gets an empty stage
    /// in round robin until the queue starts, and reads every frame this host writes for it by
    /// those rules.
    #[test]
    fn a_peer_before_27_reads_a_round_robin_room_by_its_own_rules() {
        let mut s = RoomState::default();
        for i in 0..3u8 {
            join(
                &mut s,
                PeerId([i + 1; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        let go = |s: &mut RoomState, who: u8, i: Intent| {
            crate::room::apply(s, MemberIdx(who), i, 0).unwrap();
        };
        let queue = key(1, SourceId::QUEUE.0);
        let song = Intent::Enqueue {
            title: "a".into(),
            duration_ms: None,
        };
        go(&mut s, 1, song);
        go(
            &mut s,
            0,
            Intent::SetMode(ModeKind::RoundRobin { turn_ms: 30_000 }),
        );
        assert_eq!(
            s.first_seat(),
            Some(queue),
            "the queue holds the stage before it starts"
        );
        assert!(s.turns.is_some(), "the room plays turns");
        assert_eq!(validate_state(&s), Ok(()), "a peer on /27 takes it");
        assert!(
            old_rules::validate_state(&s).is_err(),
            "an older peer does not"
        );
        // Every frame the host writes for an older peer, read as that peer reads it.
        let read = |s: &RoomState, version: Version| {
            let frames = [
                HostMsg::State(s.clone()),
                HostMsg::Welcome {
                    you: MemberIdx(2),
                    state: s.clone(),
                },
                HostMsg::Turns(s.turns_at(0)),
            ];
            let mut d = FrameDecoder::<HostMsg>::speaking(version);
            let mut states = Vec::new();
            for msg in &frames {
                let Some(frame) = encode_frame_for(msg, version) else {
                    assert!(
                        matches!(msg, HostMsg::Turns(_)),
                        "{version:?} lacks {msg:?}"
                    );
                    continue;
                };
                d.push(&frame);
                match d.next_msg() {
                    Ok(Some(HostMsg::State(state) | HostMsg::Welcome { state, .. })) => {
                        states.push(state);
                    }
                    Ok(Some(HostMsg::Turns(_))) if version >= Version::V27 => {}
                    other => panic!("{version:?} reads {other:?}"),
                }
            }
            states
        };
        for old in spoken(..Version::V27) {
            for seen in read(&s, old) {
                assert_eq!(
                    seen.first_seat(),
                    None,
                    "an empty stage until the queue starts"
                );
                assert_eq!(seen.mode, s.mode, "and the turn's limit");
                assert_eq!(old_rules::validate_state(&seen), Ok(()), "{old:?}");
            }
        }
        for seen in read(&s, Version::V27) {
            assert_eq!(seen.stage, s.stage, "a peer on /27 gets the stage");
            assert_eq!(seen.turns, None, "and the turns in a message of their own");
        }
        // Once its owner starts the queue, every peer sees it all.
        go(&mut s, 1, Intent::Publish(SourceId::QUEUE, info("queue")));
        for old in spoken(..Version::V27) {
            assert_eq!(*state_for(&s, old), s, "{old:?}");
            for seen in read(&s, old) {
                assert_eq!(old_rules::validate_state(&seen), Ok(()), "{old:?}");
            }
        }
        // A live share on stage is no queue: nothing to hide.
        go(&mut s, 2, Intent::Publish(SourceId(0), info("music")));
        go(&mut s, 0, Intent::PassTurn);
        assert_eq!(s.first_seat(), Some(key(2, 0)));
        assert_eq!(*state_for(&s, Version::V21), s);
    }

    /// An Elected room's stage and votes on a queue that has not started stay hidden only before
    /// `/24`: round robin's gate does not reach them.
    #[test]
    fn the_round_robin_gate_leaves_the_elected_one_alone() {
        let mut s = RoomState::default();
        for i in 0..2u8 {
            join(
                &mut s,
                PeerId([i + 1; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        let go = |s: &mut RoomState, who: u8, i: Intent| {
            crate::room::apply(s, MemberIdx(who), i, 0).unwrap();
        };
        go(
            &mut s,
            1,
            Intent::Enqueue {
                title: "a".into(),
                duration_ms: None,
            },
        );
        go(&mut s, 0, Intent::SetMode(ModeKind::Elected));
        go(&mut s, 1, Intent::Vote(Some(key(1, SourceId::QUEUE.0))));
        assert_eq!(s.first_seat(), Some(key(1, SourceId::QUEUE.0)));
        assert_eq!(*state_for(&s, Version::V24), s);
        assert_eq!(*state_for(&s, Version::V27), s);
        assert_eq!(state_for(&s, Version::V21).first_seat(), None);
        assert_eq!(state_for(&s, Version::V20).first_seat(), None);
    }

    /// Every quip and answer 0.4.0 knows keeps its bytes, though an answer's line is now a `u16`.
    /// A peer on `audiomosh/20` or `/21` is never sent a line past 0.4.0's, and a peer that sends
    /// one on either broke the protocol.
    #[test]
    fn a_line_past_0_4_0s_goes_only_to_a_peer_on_22() {
        use crate::chatter::{Cue, Quip, REPLIES, Reply, Said};
        let quips = Cue::ALL.into_iter().flat_map(|cue| {
            (0..cue.lines().len()).map(move |l| Say::Quip(Quip::new(cue, l as u8).unwrap()))
        });
        let replies = (0..REPLIES.len()).map(|l| Say::Reply(Reply::new(5, l as u16).unwrap()));
        let mut old = 0;
        for say in quips.chain(replies) {
            let known = say.since() == Version::V20;
            if known {
                old += 1;
                // 0.4.0's `Say::Quip((cue, line))` and `Say::Reply((to, line))`, one byte each.
                let want = match say {
                    Say::Quip(q) => vec![1, q.cue() as u8, <(Cue, u8)>::from(q).1],
                    Say::Reply(r) => vec![2, 5, <(u64, u16)>::from(r).1 as u8],
                    _ => unreachable!(),
                };
                assert_eq!(postcard::to_stdvec(&say).unwrap(), want, "{say:?}");
            }
            let guest = GuestMsg::Say(say.clone());
            let from = MemberIdx(1);
            let host = HostMsg::Said(Said { id: 9, from, say });
            for v in [Version::V20, Version::V21] {
                assert_eq!(encode_frame_for(&guest, v).is_some(), known, "{guest:?}");
                assert_eq!(encode_frame_for(&host, v).is_some(), known, "{host:?}");
                let mut d = FrameDecoder::<HostMsg>::speaking(v);
                d.push(&encode_frame(&host));
                let read = d.next_msg();
                let want = if known {
                    Ok(Some(host.clone()))
                } else {
                    Err(WireError::TooNew)
                };
                assert_eq!(read, want, "{host:?}");
            }
            assert_eq!(
                encode_frame_for(&host, Version::V22),
                Some(encode_frame(&host))
            );
        }
        assert_eq!(old, 26 + 14, "0.4.0's quips and answers");
    }

    /// The reactions past 0.4.0's go only to a peer on `/28`: never encoded for `/20` to `/27`,
    /// refused when a peer sends one there, and the ten before them keep their bytes.
    #[test]
    fn a_reaction_past_0_4_0s_goes_only_to_a_peer_on_28() {
        use crate::chatter::Reaction;
        let from = MemberIdx(1);
        let mut new = 0;
        for r in Reaction::ALL {
            let say = Say::React(r);
            let is_new = matches!(r.name(), "headbang" | "dizzy" | "hype");
            new += usize::from(is_new);
            assert_eq!(
                say.since(),
                if is_new { Version::V28 } else { Version::V20 }
            );
            // 0.4.0's `Say::React`, then the reaction's index.
            assert_eq!(postcard::to_stdvec(&say).unwrap(), [3, r as u8], "{r:?}");
            let guest = GuestMsg::Say(say.clone());
            let host = HostMsg::Said(Said {
                id: 9,
                from,
                say: say.clone(),
            });
            for v in spoken(..Version::V28) {
                assert_eq!(
                    encode_frame_for(&guest, v).is_some(),
                    !is_new,
                    "{r:?} {v:?}"
                );
                assert_eq!(encode_frame_for(&host, v).is_some(), !is_new, "{r:?} {v:?}");
                let mut d = FrameDecoder::<HostMsg>::speaking(v);
                d.push(&encode_frame(&host));
                let want = if is_new {
                    Err(WireError::TooNew)
                } else {
                    Ok(Some(host.clone()))
                };
                assert_eq!(d.next_msg(), want, "{r:?} {v:?}");
                let mut d = FrameDecoder::<GuestMsg>::speaking(v);
                d.push(&encode_frame(&guest));
                let want = if is_new {
                    Err(WireError::TooNew)
                } else {
                    Ok(Some(guest.clone()))
                };
                assert_eq!(d.next_msg(), want, "{r:?} {v:?}");
            }
            assert_eq!(
                encode_frame_for(&guest, Version::V28),
                Some(encode_frame(&guest))
            );
            assert_eq!(
                encode_frame_for(&host, Version::V28),
                Some(encode_frame(&host))
            );
            let mut d = FrameDecoder::<HostMsg>::speaking(Version::V28);
            d.push(&encode_frame(&host));
            assert_eq!(d.next_msg(), Ok(Some(host)));
        }
        assert_eq!(new, 3);
    }

    /// A move and the rejection of a move that would change what plays need `/29`: they go last
    /// in their enums, are never encoded for `/20` to `/28`, and a peer there that sends the move
    /// is refused.
    #[test]
    fn moving_a_queued_song_goes_last_and_needs_29() {
        let mv = GuestMsg::Intent(Intent::MoveQueued { id: 3, to: 7 });
        let refused = HostMsg::Rejected(Reject::EntryPlaying(2));
        let pass = postcard::to_stdvec(&GuestMsg::Intent(Intent::PassTurn)).unwrap()[1];
        let bad_turns = postcard::to_stdvec(&HostMsg::Rejected(Reject::BadTurns)).unwrap()[1];
        assert_eq!(postcard::to_stdvec(&mv).unwrap()[1..], [pass + 1, 3, 7]);
        assert_eq!(
            postcard::to_stdvec(&refused).unwrap()[1..],
            [bad_turns + 1, 2]
        );
        assert_eq!(mv.since(), Version::V29);
        assert_eq!(refused.since(), Version::V29);
        assert_eq!(
            HostMsg::Rejected(Reject::NotYours).since(),
            Version::V20,
            "the other rejections keep their version"
        );
        assert_eq!(encode_frame_for(&mv, Version::V29), Some(encode_frame(&mv)));
        assert_eq!(
            encode_frame_for(&refused, Version::V29),
            Some(encode_frame(&refused))
        );
        let mut d = FrameDecoder::<GuestMsg>::speaking(Version::V29);
        d.push(&encode_frame(&mv));
        assert_eq!(d.next_msg(), Ok(Some(mv.clone())));
        let mut d = FrameDecoder::<HostMsg>::speaking(Version::V29);
        d.push(&encode_frame(&refused));
        assert_eq!(d.next_msg(), Ok(Some(refused.clone())));
        for old in spoken(..Version::V29) {
            assert_eq!(encode_frame_for(&mv, old), None, "{old:?}");
            assert_eq!(encode_frame_for(&refused, old), None, "{old:?}");
            let mut d = FrameDecoder::<GuestMsg>::speaking(old);
            d.push(&encode_frame(&mv));
            assert_eq!(d.next_msg(), Err(WireError::TooNew), "{old:?}");
            let mut d = FrameDecoder::<HostMsg>::speaking(old);
            d.push(&encode_frame(&refused));
            assert_eq!(d.next_msg(), Err(WireError::TooNew), "{old:?}");
        }
        assert_eq!(
            validate_intent(&Intent::MoveQueued {
                id: u32::MAX,
                to: 0
            }),
            Ok(())
        );
    }

    /// Postcard bytes of `msg` with the avatar's wire bytes, found by their value, replaced.
    fn with_avatar_bytes<T: Message>(msg: &T, from: Avatar, to: [u8; 8]) -> Vec<u8> {
        let body = postcard::to_stdvec(msg).unwrap();
        let from = from.to_bytes();
        let at = body
            .windows(8)
            .position(|w| w == from)
            .expect("the avatar is in the body");
        let mut body = body;
        body[at..at + 8].copy_from_slice(&to);
        let mut frame = (body.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&body);
        frame
    }

    #[test]
    fn a_bad_avatar_fails_the_frame_it_came_in() {
        // Distinctive bytes, so the search above finds the avatar and nothing else.
        let marked = Avatar::from_bytes([5, 3, 4, 5, 5, 4, 11, 9]).unwrap();
        let hello = GuestMsg::Hello {
            invite: invite(),
            name: "ann".into(),
            addr: PeerAddr::default(),
            avatar: marked,
            listen_only: false,
            pass: None,
        };
        let set = GuestMsg::Intent(Intent::SetAvatar(marked));
        let mut state = sample_state();
        state.members.get_mut(&MemberIdx(1)).unwrap().avatar = marked;
        let welcome = HostMsg::Welcome {
            you: MemberIdx(1),
            state,
        };
        for field in 0..8 {
            let mut bad = marked.to_bytes();
            bad[field] = u8::MAX;
            for frame in [
                with_avatar_bytes(&hello, marked, bad),
                with_avatar_bytes(&set, marked, bad),
            ] {
                let mut d = FrameDecoder::<GuestMsg>::new();
                d.push(&frame);
                assert!(
                    matches!(d.next_msg(), Err(WireError::Decode(_))),
                    "field {field}"
                );
            }
            let mut d = FrameDecoder::<HostMsg>::new();
            d.push(&with_avatar_bytes(&welcome, marked, bad));
            assert!(
                matches!(d.next_msg(), Err(WireError::Decode(_))),
                "field {field}"
            );
        }
        // The same frames with the avatar intact decode.
        let mut d = FrameDecoder::<GuestMsg>::new();
        d.push(&with_avatar_bytes(&hello, marked, marked.to_bytes()));
        assert_eq!(d.next_msg(), Ok(Some(hello)));
    }

    fn multi_state() -> RoomState {
        let mut s = sample_state();
        let member = |name: &str| Member {
            peer: PeerId([name.len() as u8; 32]),
            name: name.into(),
            sources: [(SourceId(0), info("music"))].into(),
            vote: None,
            joined: 0,
            addr: PeerAddr::default(),
            away_until: None,
            avatar: Avatar::default(),
            loves_current: false,
            listen_only: false,
            verified: false,
            loves_seat: None,
            legacy_queue: false,
        };
        for i in 2..=5 {
            s.members
                .insert(MemberIdx(i), member(&"m".repeat(i.into())));
        }
        s.members
            .get_mut(&MemberIdx(0))
            .unwrap()
            .sources
            .insert(SourceId(0), info("mine"));
        s.mode = Mode::Multi;
        s.stage = vec![Seat::new(key(1, 0)), Seat::new(key(0, 0))];
        s.stage[0].level = 40;
        s.stage[0].set_by = Some(MemberIdx(0));
        s.stage[1].level = 0;
        s
    }

    #[test]
    fn broken_seats_are_rejected_and_good_ones_pass() {
        let ok = |s: RoomState| {
            let msg = HostMsg::State(s);
            let mut d = FrameDecoder::<HostMsg>::new();
            d.push(&encode_frame(&msg));
            assert_eq!(d.next_msg(), Ok(Some(msg)));
        };
        let bad = |f: fn(&mut RoomState)| {
            let mut s = multi_state();
            f(&mut s);
            assert!(validate_state(&s).is_err());
            rejected(&HostMsg::State(s));
        };
        ok(multi_state());
        let mut full = multi_state();
        full.stage.extend((2..=3).map(|m| Seat::new(key(m, 0))));
        assert_eq!(full.stage.len(), MAX_STAGE);
        ok(full);
        let mut queue = multi_state();
        let m = queue.members.get_mut(&MemberIdx(2)).unwrap();
        m.sources.clear();
        queue.queue = sample_state().queue;
        queue.queue[0].owner = MemberIdx(2);
        queue.stage.push(Seat::new(key(2, 255)));
        ok(queue.clone());
        queue.queue.clear();
        assert!(
            validate_state(&queue).is_err(),
            "a queue with no track holds no seat"
        );
        queue.mode = Mode::Elected;
        queue.queue = sample_state().queue;
        queue.queue[0].owner = MemberIdx(2);
        queue.stage.truncate(1);
        queue.stage.push(Seat::new(key(2, 255)));
        assert!(
            validate_state(&queue).is_err(),
            "an unpublished queue holds a seat only in Open and Multi"
        );

        bad(|s| s.stage.extend((2..=4).map(|m| Seat::new(key(m, 0)))));
        bad(|s| s.stage.push(Seat::new(key(1, 0))));
        bad(|s| {
            s.members
                .get_mut(&MemberIdx(1))
                .unwrap()
                .sources
                .insert(SourceId(1), info("again"));
            s.stage.push(Seat::new(key(1, 1)));
        });
        bad(|s| s.stage.push(Seat::new(key(2, 9))));
        bad(|s| s.stage[0].level = MAX_SEAT_LEVEL + 1);
        bad(|s| s.stage[1].set_by = Some(MemberIdx(0)));
        bad(|s| s.stage[0].set_by = Some(MemberIdx(9)));
        bad(|s| s.mode = Mode::Open);
        bad(|s| {
            s.mode = Mode::Open;
            s.stage.truncate(1);
        });
        bad(|s| {
            s.mode = Mode::Elected;
            s.stage.truncate(1);
            s.stage[0].set_by = None;
        });
        bad(|s| {
            s.mode = Mode::Open;
            s.stage.truncate(1);
            s.stage[0].level = MAX_SEAT_LEVEL;
            s.stage[0].set_by = Some(MemberIdx(0));
        });
        bad(|s| s.claimable = true);
        let mut open = multi_state();
        open.mode = Mode::Open;
        open.stage.truncate(1);
        open.stage[0] = Seat::new(key(1, 0));
        ok(open);
    }

    #[test]
    fn a_seat_level_over_the_limit_is_rejected_at_the_boundary() {
        let set = |level| Intent::SetSeatLevel {
            key: key(1, 0),
            level,
        };
        for level in [0, 50, MAX_SEAT_LEVEL] {
            assert_eq!(GuestMsg::Intent(set(level)).validate(), Ok(()));
        }
        for level in [MAX_SEAT_LEVEL + 1, u8::MAX] {
            rejected(&GuestMsg::Intent(set(level)));
        }
        assert!(matches!(
            validate_intent(&set(MAX_SEAT_LEVEL + 1)),
            Err(WireError::Limit(_))
        ));
    }

    #[test]
    fn multi_adds_variants_last_and_its_intents_need_v26() {
        let tag = |m: &GuestMsg| postcard::to_stdvec(m).unwrap()[1];
        let leave = GuestMsg::Intent(Intent::LeaveStage(key(1, 0)));
        let level = GuestMsg::Intent(Intent::SetSeatLevel {
            key: key(1, 0),
            level: 5,
        });
        assert_eq!((tag(&leave), tag(&level)), (13, 14));
        let multi = GuestMsg::Intent(Intent::SetMode(ModeKind::Multi));
        for m in [&leave, &level, &multi] {
            assert_eq!(m.since(), Version::V26, "{m:?}");
            for old in [
                Version::V20,
                Version::V21,
                Version::V22,
                Version::V23,
                Version::V24,
                Version::V25,
            ] {
                assert_eq!(encode_frame_for(m, old), None, "{m:?} on {old:?}");
            }
            assert_eq!(encode_frame_for(m, Version::V26), Some(encode_frame(m)));
        }
        assert_eq!(
            GuestMsg::Intent(Intent::SetMode(ModeKind::Queue)).since(),
            Version::V20
        );
        assert_eq!(
            GuestMsg::Intent(Intent::SetAvatar(Avatar::default())).since(),
            Version::V20
        );
        let mode = |m| postcard::to_stdvec(&m).unwrap()[0];
        assert_eq!(mode(crate::room::Mode::Queue), 3);
        assert_eq!(mode(crate::room::Mode::Multi), 4);
        let kind = |m| postcard::to_stdvec(&m).unwrap()[0];
        assert_eq!((kind(ModeKind::Queue), kind(ModeKind::Multi)), (3, 4));
        let reject = |r| postcard::to_stdvec(&r).unwrap()[0];
        assert_eq!(reject(Reject::NotHosting), 24);
        assert_eq!(
            (reject(Reject::StageFull), reject(Reject::NotSeated)),
            (25, 26)
        );
    }

    #[test]
    fn over_limit_room_states_are_rejected() {
        let member = |name: &str| Member {
            peer: PeerId([0; 32]),
            name: name.into(),
            sources: Default::default(),
            vote: None,
            joined: 0,
            addr: PeerAddr::default(),
            away_until: None,
            avatar: Avatar::default(),
            loves_current: true,
            listen_only: false,
            verified: false,
            loves_seat: None,
            legacy_queue: false,
        };
        let mut s = sample_state();
        for i in 2..=16 {
            s.members.insert(MemberIdx(i), member("m"));
        }
        assert_eq!(s.members.len(), 17);
        rejected(&HostMsg::State(s));

        let mutate = |f: fn(&mut RoomState)| {
            let mut s = sample_state();
            f(&mut s);
            rejected(&HostMsg::Welcome {
                you: MemberIdx(0),
                state: s,
            });
        };
        mutate(|s| s.mode_by = Some(MemberIdx(9)));
        mutate(|s| s.members.get_mut(&MemberIdx(0)).unwrap().name = "x".repeat(33));
        mutate(|s| s.members.get_mut(&MemberIdx(0)).unwrap().name = "a\u{2067}b".into());
        mutate(|s| s.members.get_mut(&MemberIdx(0)).unwrap().name = "BO".into());
        mutate(|s| s.queue[0].title = "x\u{2029}".into());
        mutate(|s| {
            let m = s.members.get_mut(&MemberIdx(1)).unwrap();
            m.sources.insert(SourceId(5), info(&"x".repeat(65)));
        });
        mutate(|s| {
            let m = s.members.get_mut(&MemberIdx(1)).unwrap();
            for i in 1..9 {
                m.sources.insert(SourceId(i), info("x"));
            }
        });
        mutate(|s| s.queue[0].title = "x".repeat(129));
        mutate(|s| s.queue = vec![s.queue[0].clone(); MAX_QUEUE + 1]);
        mutate(|s| s.former = vec![PeerId([7; 32]); MAX_FORMER + 1]);
        mutate(|s| s.stage = vec![Seat::new(key(5, 5))]);
        mutate(|s| s.fallback = Some(key(1, 0)));
        mutate(|s| {
            s.mode = Mode::Queue;
            s.fallback = Some(key(5, 5));
        });
        mutate(|s| {
            s.mode = Mode::Queue;
            let m = s.members.get_mut(&MemberIdx(1)).unwrap();
            m.sources.insert(SourceId::QUEUE, info("song"));
            s.fallback = Some(key(1, 255));
        });
        // A queue holds the stage unpublished only in Open, Elected and Multi mode, and only with a
        // track.
        mutate(|s| {
            s.mode = Mode::Queue;
            s.stage = vec![Seat::new(key(0, 255))];
        });
        mutate(|s| {
            s.mode = Mode::Open;
            s.stage = vec![Seat::new(key(1, 255))];
        });
        mutate(|s| s.claimable = true);
        mutate(|s| {
            s.mode = Mode::Open;
            s.claimable = true;
        });
        mutate(|s| {
            s.mode = Mode::Queue;
            s.stage = Vec::new();
            s.claimable = true;
        });
        mutate(|s| s.members.get_mut(&MemberIdx(0)).unwrap().vote = Some(key(5, 5)));
        mutate(|s| s.members.get_mut(&MemberIdx(0)).unwrap().vote = Some(key(5, 255)));
        mutate(|s| s.queue[0].owner = MemberIdx(9));
        mutate(|s| s.queue[0].repeat = Repeat::Times(0));
        mutate(|s| s.queue[0].repeat = Repeat::Times(MAX_REPEAT + 1));
        mutate(|s| s.queue[0].effects.speed = *SPEEDS.end() + 1);
        mutate(|s| s.queue[0].effects.pitch = Some(MAX_PITCH as i8 + 1));
        mutate(|s| s.queue[0].effects.bass_db = MAX_BASS_DB + 1);
        mutate(|s| s.queue[0].effects.reverb = MAX_REVERB + 1);
        mutate(|s| {
            s.mode = Mode::RoundRobin {
                turn_ms: 1,
                next_at_ms: 0,
            }
        });
        mutate(|s| s.host = MemberIdx(7));
        mutate(|s| s.members.get_mut(&MemberIdx(0)).unwrap().away_until = Some(1));
        mutate(|s| s.heir = Some(MemberIdx(0)));
        mutate(|s| s.heir = Some(MemberIdx(7)));
        mutate(|s| s.epoch = MAX_COUNT + 1);
        mutate(|s| s.term = u64::MAX);
        mutate(|s| s.next_join = MAX_COUNT + 1);
        mutate(|s| s.members.get_mut(&MemberIdx(1)).unwrap().addr.relay = Some(String::new()));
        mutate(|s| s.members.get_mut(&MemberIdx(1)).unwrap().addr.relay = Some("x".repeat(257)));
        mutate(|s| {
            s.members.get_mut(&MemberIdx(1)).unwrap().addr.relay = Some("https://a b/".into())
        });
        mutate(|s| {
            let direct = &mut s.members.get_mut(&MemberIdx(1)).unwrap().addr.direct;
            *direct = vec![direct[0]; MAX_DIRECT_ADDRS + 1];
        });
        let claim = HostMsg::Claim {
            term: MAX_COUNT + 1,
        };
        assert_eq!(claim.validate(), Err(WireError::Limit("counter too large")));
        let mut s = sample_state();
        s.mode = Mode::Queue;
        s.fallback = Some(key(1, 0));
        assert!(validate_state(&s).is_ok(), "a live share in Queue mode");
        let mut s = sample_state();
        s.mode = Mode::Open;
        s.stage = vec![Seat::new(key(0, 255))];
        assert!(
            validate_state(&s).is_ok(),
            "an Open queue before its source is published"
        );
        s.stage = Vec::new();
        s.claimable = true;
        assert!(
            validate_state(&s).is_ok(),
            "an empty Open stage free to claim"
        );
        // An away guest is fine; only the host must be connected.
        let mut s = sample_state();
        s.members.get_mut(&MemberIdx(1)).unwrap().away_until = Some(1);
        assert!(validate_state(&s).is_ok());
    }

    #[test]
    fn datagram_round_trip_and_layout() {
        let h = AudioHeader {
            member: MemberIdx(3),
            source: SourceId(255),
            seq: 0x0403_0201,
        };
        let mut out = vec![9, 9];
        encode_datagram(&h, &[0xaa, 0xbb], &mut out).unwrap();
        assert_eq!(out, [1, 3, 255, 1, 2, 3, 4, 0xaa, 0xbb]);
        assert_eq!(parse_datagram(&out).unwrap(), (h, &[0xaa, 0xbb][..]));
        let mut out = Vec::new();
        encode_datagram(&h, &[], &mut out).unwrap();
        assert_eq!(parse_datagram(&out).unwrap(), (h, &[][..]));
    }

    #[test]
    fn bad_datagrams_are_rejected() {
        let h = AudioHeader {
            member: MemberIdx(0),
            source: SourceId(0),
            seq: 1,
        };
        let mut ok = Vec::new();
        encode_datagram(&h, &[0; MAX_OPUS_PAYLOAD], &mut ok).unwrap();
        assert!(parse_datagram(&ok).is_ok());
        let mut bad = ok.clone();
        bad[0] = 2;
        assert_eq!(parse_datagram(&bad), Err(WireError::BadKind(2)));
        assert_eq!(parse_datagram(&ok[..6]), Err(WireError::Short));
        assert_eq!(parse_datagram(&[]), Err(WireError::Short));
        ok.push(0);
        assert_eq!(
            parse_datagram(&ok),
            Err(WireError::PayloadTooLarge(MAX_OPUS_PAYLOAD + 1))
        );
        let mut out = Vec::new();
        assert_eq!(
            encode_datagram(&h, &[0; MAX_OPUS_PAYLOAD + 1], &mut out),
            Err(WireError::PayloadTooLarge(MAX_OPUS_PAYLOAD + 1))
        );
    }

    #[test]
    fn largest_valid_state_fits_one_frame() {
        let wide = |n: usize| "\u{1D11E}".repeat(n);
        let mut s = RoomState {
            epoch: MAX_COUNT,
            mode: Mode::RoundRobin {
                turn_ms: MAX_TURN_MS,
                next_at_ms: u64::MAX,
            },
            next_queue_id: u32::MAX,
            term: MAX_COUNT,
            heir: Some(MemberIdx(1)),
            next_join: MAX_COUNT,
            ..RoomState::default()
        };
        for m in 0..MAX_MEMBERS as u8 {
            let sources = (0..MAX_SOURCES_PER_MEMBER as u8)
                .map(|i| (SourceId(200 + i), info(&wide(MAX_LABEL_CHARS))))
                .collect();
            let member = Member {
                peer: PeerId([m; 32]),
                // Names must differ, so the last char is a distinct 4-byte letter.
                name: format!(
                    "{}{}",
                    wide(MAX_NAME_CHARS - 1),
                    char::from_u32(0x1D400 + u32::from(m)).unwrap()
                ),
                sources,
                vote: Some(key(m, 200)),
                joined: u64::MAX - u64::from(m),
                addr: PeerAddr {
                    relay: Some("r".repeat(MAX_RELAY_URL_CHARS)),
                    direct: vec![
                        SocketAddr::from((Ipv6Addr::from(u128::MAX), u16::MAX));
                        MAX_DIRECT_ADDRS
                    ],
                },
                // Every guest is away; the host must not be.
                away_until: (m != 0).then_some(u64::MAX),
                avatar: Avatar::random([u8::MAX; 8]),
                loves_current: true,
                listen_only: false,
                verified: false,
                loves_seat: None,
                legacy_queue: false,
            };
            s.members.insert(MemberIdx(m), member);
        }
        s.stage = vec![Seat::new(key(0, 200))];
        // No fallback: only Queue mode holds one, and its 3 bytes are less than round robin's.
        s.former = (0..MAX_FORMER as u8)
            .map(|i| PeerId([0xf0 + i; 32]))
            .collect();
        for i in 0..MAX_QUEUE as u32 {
            s.queue.push(QueueEntry {
                id: u32::MAX - i,
                owner: MemberIdx(15),
                title: wide(MAX_TITLE_CHARS),
                duration_ms: Some(u32::MAX),
                repeat: Repeat::Times(MAX_REPEAT),
                played: u32::MAX,
                effects: Effects {
                    speed: *SPEEDS.end(),
                    pitch: Some(-(MAX_PITCH as i8)),
                    bass_db: MAX_BASS_DB,
                    reverb: MAX_REVERB,
                },
            });
        }
        let msg = HostMsg::Welcome {
            you: MemberIdx(15),
            state: s,
        };
        let frame = encode_frame(&msg);
        assert!(
            frame.len() - 4 <= MAX_CONTROL_FRAME,
            "{} bytes",
            frame.len()
        );
        let mut dec = FrameDecoder::<HostMsg>::new();
        dec.push(&frame);
        assert_eq!(dec.next_msg(), Ok(Some(msg)));
    }

    use super::v20::{HostMsg20, RoomState20, validate_state_0_4_0};

    fn multi_room(n: u8, seated: &[u8]) -> RoomState {
        use crate::room::apply;
        let mut s = RoomState::default();
        for i in 0..n {
            let name = format!("m{i}");
            join(
                &mut s,
                PeerId([i + 1; 32]),
                name.into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        apply(&mut s, MemberIdx(0), Intent::SetMode(ModeKind::Multi), 0).unwrap();
        for i in 0..n {
            let share = Intent::Publish(SourceId(0), info("x"));
            apply(&mut s, MemberIdx(i), share, 0).unwrap();
        }
        for seat in s.stage.clone() {
            let leave = Intent::LeaveStage(seat.key);
            apply(&mut s, seat.key.member, leave, 0).unwrap();
        }
        for &i in seated {
            apply(&mut s, MemberIdx(i), Intent::TakeStage(key(i, 0)), 0).unwrap();
        }
        s
    }

    fn v20_frame(msg: &HostMsg, receiver: Option<MemberIdx>) -> Vec<u8> {
        let peer = Peer {
            version: Version::V20,
            member: receiver,
        };
        encode_frame_for(msg, peer).expect("0.4.0 knows this message")
    }

    fn read_as_0_4_0(frame: &[u8]) -> HostMsg20 {
        postcard::from_bytes(&frame[4..]).expect("0.4.0 reads it")
    }

    /// The states the goldens were written from, by the `v0.4.0` tag's own code: the same
    /// builder with `stage = Some(key)`, whose `postcard::to_stdvec` of `HostMsg::State` and
    /// `Welcome { you: 1 }` is in `v20_golden.txt`.
    fn golden_states() -> Vec<(&'static str, RoomState)> {
        let elected = sample_state();
        let mut open = sample_state();
        open.mode = Mode::Open;
        open.members.get_mut(&MemberIdx(1)).unwrap().vote = None;
        let mut round_robin = open.clone();
        round_robin.mode = Mode::RoundRobin {
            turn_ms: 20_000,
            next_at_ms: 5,
        };
        let mut claimable = open.clone();
        claimable.stage = Vec::new();
        claimable.claimable = true;
        vec![
            ("elected", elected),
            ("open", open),
            ("round_robin", round_robin),
            ("claimable", claimable),
        ]
    }

    #[test]
    fn v20_goldens() {
        let goldens: Vec<(&str, &str, &str)> = include_str!("wire/v20_golden.txt")
            .lines()
            .map(|l| {
                let mut p = l.split(' ');
                (p.next().unwrap(), p.next().unwrap(), p.next().unwrap())
            })
            .collect();
        assert_eq!(goldens.len(), 2 * golden_states().len());
        for (name, state) in golden_states() {
            for (kind, msg) in [
                (
                    "welcome",
                    HostMsg::Welcome {
                        you: MemberIdx(1),
                        state: state.clone(),
                    },
                ),
                ("state", HostMsg::State(state.clone())),
            ] {
                let (_, _, want) = goldens
                    .iter()
                    .find(|g| (g.0, g.1) == (name, kind))
                    .unwrap_or_else(|| panic!("no golden for {name} {kind}"));
                let frame = v20_frame(&msg, Some(MemberIdx(1)));
                assert_eq!(hex(&frame[4..]), *want, "{name} {kind}");
                let mut d = FrameDecoder::<HostMsg>::speaking(Version::V20);
                d.push(&frame);
                let want = from_an_older_host(&msg);
                assert_eq!(d.next_msg(), Ok(Some(want)), "{name} {kind}");
            }
        }
    }

    /// The bytes the dev builds write on `/21` are the bytes this build writes for a `/21` member,
    /// and this build reads them back. `wire/v21_golden.txt` is what c12feca, the commit of
    /// 0.4.1-dev.98, writes on `/21` for the rooms of `golden_states` and for progress, by the
    /// same builder with `stage = Some(key)`; that build's own `/21` reader took each frame back.
    /// Its rooms are 0.4.0's bytes in `v20_golden.txt`: `/21` changed no layout. A peer on `/22`,
    /// `/23` or `/24` gets the same bytes: `/22` and `/23` added only bubbles and looks, and `/24`
    /// only what a room it gets may hold.
    #[test]
    fn v21_goldens() {
        let goldens: std::collections::BTreeMap<&str, &str> = include_str!("wire/v21_golden.txt")
            .lines()
            .map(|l| l.rsplit_once(' ').unwrap())
            .collect();
        let mut host = Vec::new();
        for (name, state) in golden_states() {
            let welcome = HostMsg::Welcome {
                you: MemberIdx(1),
                state: state.clone(),
            };
            host.push((format!("{name} welcome"), welcome));
            host.push((format!("{name} state"), HostMsg::State(state)));
        }
        host.push((
            "progress host".into(),
            HostMsg::Progress(key(1, 0), Some(progress())),
        ));
        host.push(("cleared host".into(), HostMsg::Progress(key(1, 0), None)));
        assert_eq!(goldens.len(), host.len() + 1);
        for version in [
            Version::V21,
            Version::V22,
            Version::V23,
            Version::V24,
            Version::V25,
        ] {
            let peer = Peer {
                version,
                member: Some(MemberIdx(1)),
            };
            for (label, msg) in &host {
                let frame = encode_frame_for(msg, peer).unwrap();
                assert_eq!(
                    hex(&frame[4..]),
                    goldens[label.as_str()],
                    "{label} {version:?}"
                );
                let mut d = FrameDecoder::<HostMsg>::speaking(version);
                d.push(&frame);
                let want = from_an_older_host(msg);
                assert_eq!(d.next_msg(), Ok(Some(want)), "{label} {version:?}");
            }
            let said = GuestMsg::Progress(SourceId(0), Some(progress()));
            let frame = encode_frame_for(&said, version).unwrap();
            assert_eq!(hex(&frame[4..]), goldens["progress guest"], "{version:?}");
            let mut d = FrameDecoder::<GuestMsg>::speaking(version);
            d.push(&frame);
            assert_eq!(d.next_msg(), Ok(Some(said)));
        }
    }

    #[test]
    fn v20_and_v21_write_the_same_bytes_for_what_did_not_change() {
        let mut checked = 0;
        for m in host_msgs() {
            if m.since() > Version::V20 || matches!(m, HostMsg::Welcome { .. } | HostMsg::State(_))
            {
                continue;
            }
            for receiver in [None, Some(MemberIdx(2))] {
                assert_eq!(v20_frame(&m, receiver), encode_frame(&m), "{m:?}");
            }
            checked += 1;
        }
        assert!(checked >= 10, "{checked}");
    }

    #[test]
    fn a_multi_room_shows_a_v20_member_its_own_seat_or_the_first() {
        let s = multi_room(4, &[2, 0, 3]);
        assert_eq!(s.stage.len(), 3);
        let seen = |receiver| match read_as_0_4_0(&v20_frame(&HostMsg::State(s.clone()), receiver))
        {
            HostMsg20::State(v) => v,
            other => panic!("{other:?}"),
        };
        assert_eq!(seen(Some(MemberIdx(0))).stage, Some(key(0, 0)));
        assert_eq!(seen(Some(MemberIdx(3))).stage, Some(key(3, 0)));
        assert_eq!(seen(Some(MemberIdx(1))).stage, Some(key(2, 0)));
        assert_eq!(seen(None).stage, Some(key(2, 0)));
        let v = seen(Some(MemberIdx(1)));
        assert_eq!(v.mode, v20::Mode20::Open);
        assert_eq!((v.fallback, v.claimable), (None, false));
        assert_eq!(v.members, v30::members_of(&s.members));
        let welcome = HostMsg::Welcome {
            you: MemberIdx(3),
            state: s.clone(),
        };
        let HostMsg20::Welcome { you, state } = read_as_0_4_0(&v20_frame(&welcome, None)) else {
            panic!()
        };
        assert_eq!((you, state.stage), (MemberIdx(3), Some(key(3, 0))));
        assert_eq!(
            RoomState20::of(&multi_room(2, &[]), Some(MemberIdx(1))).stage,
            None
        );
    }

    #[test]
    fn a_v20_member_sees_only_the_fans_of_the_seat_it_is_shown() {
        let mut s = multi_room(4, &[2, 0, 3]);
        for (fan, seat) in [(0, key(3, 0)), (1, key(2, 0)), (2, key(0, 0))] {
            let m = s.members.get_mut(&MemberIdx(fan)).unwrap();
            (m.loves_current, m.loves_seat) = (true, Some(seat));
        }
        let fans = |receiver| -> Vec<u8> {
            let v = RoomState20::of(&s, receiver);
            v.members
                .iter()
                .filter(|(_, m)| m.loves_current)
                .map(|(i, _)| i.0)
                .collect()
        };
        assert_eq!(fans(Some(MemberIdx(3))), vec![0], "its own seat");
        assert_eq!(fans(Some(MemberIdx(0))), vec![2], "its own seat");
        assert_eq!(fans(Some(MemberIdx(1))), vec![1], "the first seat");
        assert_eq!(fans(None), vec![1], "the first seat");
        assert_eq!(s.members.values().filter(|m| m.loves_current).count(), 3);
    }

    #[test]
    fn a_v20_member_is_not_shown_seat_levels() {
        use crate::room::apply;
        let mut s = multi_room(2, &[0, 1]);
        let plain = v20_frame(&HostMsg::State(s.clone()), Some(MemberIdx(0)));
        apply(
            &mut s,
            MemberIdx(0),
            Intent::SetSeatLevel {
                key: key(1, 0),
                level: 30,
            },
            0,
        )
        .unwrap();
        assert_ne!(s.seat(key(1, 0)).unwrap().level, MAX_SEAT_LEVEL);
        let leveled = v20_frame(&HostMsg::State(s), Some(MemberIdx(0)));
        assert_ne!(plain, leveled);
        let (a, b) = (read_as_0_4_0(&plain), read_as_0_4_0(&leveled));
        let (HostMsg20::State(mut a), HostMsg20::State(b)) = (a, b) else {
            panic!()
        };
        a.epoch = b.epoch;
        assert_eq!(a, b);
    }

    #[test]
    fn a_rejection_0_4_0_lacks_goes_out_as_wrong_mode() {
        for reject in [Reject::StageFull, Reject::NotSeated] {
            let frame = v20_frame(&HostMsg::Rejected(reject), None);
            assert_eq!(frame, encode_frame(&HostMsg::Rejected(Reject::WrongMode)));
        }
        let not_yours = HostMsg::Rejected(Reject::NotYours);
        assert_eq!(v20_frame(&not_yours, None), encode_frame(&not_yours));
    }

    #[test]
    fn a_single_stage_room_round_trips_through_0_4_0() {
        for (name, state) in golden_states() {
            for receiver in [None, Some(MemberIdx(0)), Some(MemberIdx(1))] {
                let back = RoomState20::of(&state, receiver).into_state();
                assert_eq!(back, as_before_38(&state), "{name} {receiver:?}");
            }
        }
        let multi = multi_room(3, &[1]);
        let mut open = multi.clone();
        open.mode = Mode::Open;
        assert_eq!(
            RoomState20::of(&multi, None).into_state(),
            as_before_38(&open)
        );
    }

    #[test]
    fn a_v20_decoder_reads_0_4_0s_messages_and_nothing_newer() {
        let s = multi_room(3, &[0, 1]);
        let mut d = FrameDecoder::<HostMsg>::speaking(Version::V20);
        d.push(&v20_frame(&HostMsg::State(s), Some(MemberIdx(1))));
        let Ok(Some(HostMsg::State(read))) = d.next_msg() else {
            panic!()
        };
        assert_eq!(read.stage, vec![Seat::new(key(1, 0))]);
        assert_eq!(read.mode, Mode::Open);
        assert_eq!(validate_state(&read), Ok(()));
        assert_eq!(
            encode_frame_for(&HostMsg::Progress(key(0, 0), None), Version::V20),
            None
        );
    }

    #[test]
    fn what_a_v20_member_is_shown_passes_0_4_0s_checks() {
        for seated in [&[][..], &[0], &[3, 1], &[0, 1, 2], &[2, 3, 1, 0]] {
            let s = multi_room(4, seated);
            assert_eq!(validate_state(&s), Ok(()));
            for receiver in (0..5).map(|i| (i < 4).then_some(MemberIdx(i))) {
                let v = RoomState20::of(&s, receiver);
                assert_eq!(validate_state_0_4_0(&v), Ok(()), "{seated:?} {receiver:?}");
            }
        }
    }

    /// The golden bytes are those a build before `audiomosh/31` writes: one `Hello`, and the
    /// `Welcome { you: 1 }` and `State` of two rooms, under `20` in the layout of `/20` to `/25`
    /// and under `26` in that of `/26` to `/30`.
    #[test]
    fn a_peer_before_v31_gets_the_bytes_it_got_and_reads_no_listeners() {
        let golden = |layout: &str, name: &str| {
            include_str!("wire/v30_golden.txt")
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{layout} {name} ")))
                .unwrap_or_else(|| panic!("no golden for {layout} {name}"))
        };
        let hello = |listen_only| GuestMsg::Hello {
            invite: invite(),
            name: "ann".into(),
            addr: relay(),
            avatar: Avatar::random([200; 8]),
            listen_only,
            pass: None,
        };
        let mut away = sample_state();
        away.heir = Some(MemberIdx(1));
        let m = away.members.get_mut(&MemberIdx(1)).unwrap();
        m.away_until = Some(77);
        m.loves_current = true;

        let welcome = |state| HostMsg::Welcome {
            you: MemberIdx(1),
            state,
        };
        for version in spoken(..Version::V31) {
            let peer = Peer {
                version,
                member: Some(MemberIdx(1)),
            };
            let frame = encode_frame_for(&hello(true), peer).unwrap();
            assert_eq!(hex(&frame[4..]), golden("all", "hello"), "{version:?}");
            let mut d = FrameDecoder::<GuestMsg>::speaking(version);
            d.push(&frame);
            assert_eq!(d.next_msg(), Ok(Some(hello(false))), "{version:?}");

            let layout = if version < Version::V26 { "20" } else { "26" };
            for (room, state) in [("away", away.clone()), ("multi", multi_state())] {
                let mut listening = state.clone();
                let mut shown = state.clone();
                for (idx, m) in &mut listening.members {
                    m.listen_only = true;
                    shown.members.get_mut(idx).unwrap().joined += MAX_COUNT + 1;
                }
                for (kind, plain) in [
                    ("welcome", welcome as fn(RoomState) -> HostMsg),
                    ("state", HostMsg::State),
                ] {
                    let name = format!("{room}_{kind}");
                    let frame = |s: &RoomState| encode_frame_for(&plain(s.clone()), peer).unwrap();
                    assert_eq!(
                        hex(&frame(&state)[4..]),
                        golden(layout, &name),
                        "{version:?} {name}"
                    );
                    // With listeners only `joined` differs from those bytes.
                    assert_eq!(frame(&listening), frame(&shown), "{version:?} {name}");
                    let mut d = FrameDecoder::<HostMsg>::speaking(version);
                    d.push(&frame(&listening));
                    let (Ok(Some(HostMsg::Welcome { state: read, .. }))
                    | Ok(Some(HostMsg::State(read)))) = d.next_msg()
                    else {
                        panic!("{version:?} {name} does not decode");
                    };
                    if version >= Version::V26 {
                        assert_eq!(read, as_before_38(&shown), "{version:?} {name}");
                    } else {
                        let joined = |s: &RoomState| {
                            s.members.values().map(|m| m.joined).collect::<Vec<_>>()
                        };
                        assert_eq!(joined(&read), joined(&shown), "{version:?} {name}");
                    }
                    assert!(read.members.values().all(|m| !m.listen_only));
                }
            }
        }
    }

    /// A `/30` member promotes only for a dial from behind it, so the one that hosts next must see
    /// a listener that joined before it as behind it.
    #[test]
    fn a_listener_that_joined_first_can_promote_a_v30_member() {
        use crate::migrate::{Answer, DIAL_MS, SETTLE_MS, Search};
        use crate::room::{Profile, join};
        let mut s = RoomState::default();
        let join_one = |s: &mut RoomState, key: u8, profile: Profile| {
            join(s, PeerId([key; 32]), profile, PeerAddr::default()).unwrap()
        };
        join_one(&mut s, 1, "host".into());
        let lou = join_one(&mut s, 2, Profile::listener("lou", Avatar::default()));
        let ann = join_one(&mut s, 3, "ann".into());

        let mut d = FrameDecoder::<HostMsg>::speaking(Version::V30);
        d.push(&encode_frame_for(&HostMsg::State(s), Version::V30).unwrap());
        let Ok(Some(HostMsg::State(read))) = d.next_msg() else {
            panic!("no state");
        };
        let mut search = Search::new(&read, ann, 0);
        assert_eq!(search.behind(), [lou]);
        search.tick(DIAL_MS);
        // Lou is searching too, so it answers ann's dial with `NotHosting`.
        search.answer(lou, Answer::NotHosting, DIAL_MS);
        assert!(search.may_promote(lou, SETTLE_MS));
    }

    #[test]
    fn v31_says_who_only_listens() {
        let hello = GuestMsg::Hello {
            invite: invite(),
            name: "ann".into(),
            addr: relay(),
            avatar: Avatar::default(),
            listen_only: true,
            pass: None,
        };
        let mut state = sample_state();
        state.members.get_mut(&MemberIdx(1)).unwrap().listen_only = true;
        state.mode_locked = true;
        let mut d = FrameDecoder::<GuestMsg>::speaking(Version::V31);
        d.push(&encode_frame_for(&hello, Version::V31).unwrap());
        assert_eq!(d.next_msg(), Ok(Some(hello)));
        let welcome = HostMsg::Welcome {
            you: MemberIdx(1),
            state: state.clone(),
        };
        let mut d = FrameDecoder::<HostMsg>::speaking(Version::V31);
        for msg in [welcome, HostMsg::State(state)] {
            d.push(&encode_frame_for(&msg, Version::V31).unwrap());
            assert_eq!(d.next_msg(), Ok(Some(msg)));
        }
    }

    /// The messages `audiomosh/38` adds come last in `Intent` and `Reject`, and these are their
    /// bytes. A connection on `/35` or older carries none: the lock is not sent, and each
    /// refusal goes as the one that version knows.
    #[test]
    fn the_mode_lock_messages_go_last_and_need_38() {
        let lock = GuestMsg::Intent(Intent::SetModeLock(true));
        assert_eq!(hex(&postcard::to_stdvec(&lock).unwrap()), "011201");
        assert_eq!(lock.since(), Version::V38);
        let refusals = [(Reject::ModeLocked, "021d"), (Reject::ModeTooSoon, "021e")]
            .map(|(r, bytes)| (HostMsg::Rejected(r), bytes));
        for (refusal, bytes) in &refusals {
            assert_eq!(hex(&postcard::to_stdvec(refusal).unwrap()), *bytes);
            assert_eq!(refusal.since(), Version::V38, "{refusal:?}");
        }
        for old in spoken(..Version::V38) {
            assert_eq!(encode_frame_for(&lock, old), None, "{old:?}");
            let mut d = FrameDecoder::<GuestMsg>::speaking(old);
            d.push(&encode_frame(&lock));
            assert_eq!(d.next_msg(), Err(WireError::TooNew), "{old:?}");
            for (refusal, _) in &refusals {
                assert_eq!(
                    encode_frame_for(refusal, old),
                    Some(encode_frame(&HostMsg::Rejected(Reject::NotHost))),
                    "{refusal:?} on {old:?}"
                );
                let mut d = FrameDecoder::<HostMsg>::speaking(old);
                d.push(&encode_frame(refusal));
                assert_eq!(
                    d.next_msg(),
                    Err(WireError::TooNew),
                    "{refusal:?} on {old:?}"
                );
            }
        }
        let mut d = FrameDecoder::<GuestMsg>::speaking(Version::V38);
        d.push(&encode_frame_for(&lock, Version::V38).unwrap());
        assert_eq!(d.next_msg(), Ok(Some(lock)));
        for (refusal, _) in refusals {
            let mut d = FrameDecoder::<HostMsg>::speaking(Version::V38);
            d.push(&encode_frame_for(&refusal, Version::V38).unwrap());
            assert_eq!(d.next_msg(), Ok(Some(refusal)));
        }
    }

    fn read_state(msg: &HostMsg, version: Version) -> RoomState {
        let mut d = FrameDecoder::<HostMsg>::speaking(version);
        d.push(&encode_frame_for(msg, Peer::new(version).member(MemberIdx(1))).unwrap());
        match d.next_msg() {
            Ok(Some(HostMsg::Welcome { state, .. } | HostMsg::State(state))) => state,
            other => panic!("{version:?}: {other:?}"),
        }
    }

    #[test]
    fn v38_says_whether_the_mode_is_locked_and_who_set_it() {
        for (locked, by) in [(false, None), (true, Some(MemberIdx(1)))] {
            let mut state = sample_state();
            state.mode_locked = locked;
            state.mode_by = by;
            let welcome = HostMsg::Welcome {
                you: MemberIdx(1),
                state: state.clone(),
            };
            for msg in [welcome, HostMsg::State(state.clone())] {
                assert_eq!(read_state(&msg, Version::V38), state, "{locked}");
            }
        }
    }

    /// An older peer gets the same bytes whether the room is locked or not and whoever set its
    /// mode, and what it sends as a host reads as locked, since only that host can change its
    /// mode.
    #[test]
    fn a_peer_before_38_gets_no_lock_and_its_state_reads_as_locked() {
        let open = sample_state();
        let mut named = as_before_38(&open);
        named.mode_by = Some(MemberIdx(1));
        for version in spoken(..Version::V38) {
            let peer = Peer::new(version).member(MemberIdx(1));
            let msg = HostMsg::State(open.clone());
            assert_eq!(
                encode_frame_for(&msg, peer),
                encode_frame_for(&HostMsg::State(named.clone()), peer),
                "{version:?}"
            );
            let read = read_state(&msg, version);
            assert_eq!(
                (read.mode_locked, read.mode_by),
                (true, None),
                "{version:?}"
            );
        }
    }

    /// The golden bytes are those the last `audiomosh/35` build writes: the `Welcome { you: 1 }`
    /// and `State` of two rooms.
    #[test]
    fn a_peer_on_v35_gets_the_bytes_it_got() {
        let golden = |name: &str| {
            include_str!("wire/v35_golden.txt")
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{name} ")))
                .unwrap_or_else(|| panic!("no golden for {name}"))
        };
        let mut away = sample_state();
        away.heir = Some(MemberIdx(1));
        let m = away.members.get_mut(&MemberIdx(1)).unwrap();
        m.away_until = Some(77);
        m.loves_current = true;
        m.listen_only = true;
        for (room, mut state) in [("away", away), ("multi", multi_state())] {
            for m in state.members.values_mut() {
                m.verified = true;
            }
            state.mode_by = Some(MemberIdx(1));
            let welcome = HostMsg::Welcome {
                you: MemberIdx(1),
                state: state.clone(),
            };
            for (kind, msg) in [
                ("welcome", welcome),
                ("state", HostMsg::State(state.clone())),
            ] {
                let name = format!("{room}_{kind}");
                let frame = encode_frame_for(&msg, Version::V35).unwrap();
                assert_eq!(hex(&frame[4..]), golden(&name), "{name}");
                assert_eq!(
                    read_state(&msg, Version::V35),
                    as_before_38(&state),
                    "{name}"
                );
            }
        }
    }

    /// A well-formed pass. Decoding checks its shape and no signature.
    fn a_pass() -> Pass {
        let mut bytes = b"audiomosh-pass-v1\x01".to_vec();
        bytes.extend([0, 0, 0, 1]);
        bytes.extend(80_351_110_224_678_912_u64.to_be_bytes());
        bytes.extend([9; 32]);
        bytes.extend(1_800_000_000_000_u64.to_be_bytes());
        bytes.extend(1_800_000_600_000_u64.to_be_bytes());
        bytes.extend([3; 64]);
        Pass::parse(&bytes).unwrap()
    }

    /// The golden bytes are those the last `audiomosh/31` build writes: a `Hello` from a member
    /// that only listens, and the `Welcome { you: 1 }` and `State` of two rooms.
    #[test]
    fn a_peer_on_v31_gets_the_bytes_it_got_and_reads_no_pass_and_no_mark() {
        let golden = |name: &str| {
            include_str!("wire/v31_golden.txt")
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{name} ")))
                .unwrap_or_else(|| panic!("no golden for {name}"))
        };
        let hello = |pass| GuestMsg::Hello {
            invite: invite(),
            name: "ann".into(),
            addr: relay(),
            avatar: Avatar::random([200; 8]),
            listen_only: true,
            pass,
        };
        let peer = Peer {
            version: Version::V31,
            member: Some(MemberIdx(1)),
        };
        let frame = encode_frame_for(&hello(Some(a_pass())), peer).unwrap();
        assert_eq!(hex(&frame[4..]), golden("hello"));
        let mut d = FrameDecoder::<GuestMsg>::speaking(Version::V31);
        d.push(&frame);
        assert_eq!(d.next_msg(), Ok(Some(hello(None))));

        let mut away = sample_state();
        away.heir = Some(MemberIdx(1));
        let m = away.members.get_mut(&MemberIdx(1)).unwrap();
        m.away_until = Some(77);
        m.loves_current = true;
        m.listen_only = true;
        for (room, state) in [("away", away), ("multi", multi_state())] {
            let mut marked = state.clone();
            for m in marked.members.values_mut() {
                m.verified = true;
            }
            let welcome = HostMsg::Welcome {
                you: MemberIdx(1),
                state: marked.clone(),
            };
            for (kind, msg) in [("welcome", welcome), ("state", HostMsg::State(marked))] {
                let name = format!("{room}_{kind}");
                let frame = encode_frame_for(&msg, peer).unwrap();
                assert_eq!(hex(&frame[4..]), golden(&name), "{name}");
                let mut d = FrameDecoder::<HostMsg>::speaking(Version::V31);
                d.push(&frame);
                let (Ok(Some(HostMsg::Welcome { state: read, .. }))
                | Ok(Some(HostMsg::State(read)))) = d.next_msg()
                else {
                    panic!("{name} does not decode");
                };
                let mut want = state.clone();
                want.mode_locked = true;
                assert_eq!(read, want, "{name}");
            }
        }
    }

    #[test]
    fn no_peer_before_v32_is_sent_a_pass_or_a_mark() {
        let hello = |pass| GuestMsg::Hello {
            invite: invite(),
            name: "ann".into(),
            addr: relay(),
            avatar: Avatar::default(),
            listen_only: false,
            pass,
        };
        let mut marked = sample_state();
        marked.members.get_mut(&MemberIdx(1)).unwrap().verified = true;
        for version in spoken(..Version::V32) {
            let peer = Peer {
                version,
                member: Some(MemberIdx(1)),
            };
            assert_eq!(
                encode_frame_for(&hello(Some(a_pass())), peer),
                encode_frame_for(&hello(None), peer),
                "{version:?}"
            );
            assert_eq!(
                encode_frame_for(&HostMsg::State(marked.clone()), peer),
                encode_frame_for(&HostMsg::State(sample_state()), peer),
                "{version:?}"
            );
        }
    }

    #[test]
    fn v32_carries_the_pass_and_says_who_is_verified() {
        let hello = |pass| GuestMsg::Hello {
            invite: invite(),
            name: "ann".into(),
            addr: relay(),
            avatar: Avatar::default(),
            listen_only: false,
            pass,
        };
        let v32 = Version::V32;
        for pass in [None, Some(a_pass())] {
            let mut d = FrameDecoder::<GuestMsg>::speaking(v32);
            d.push(&encode_frame_for(&hello(pass), v32).unwrap());
            assert_eq!(d.next_msg(), Ok(Some(hello(pass))));
        }
        let mut state = sample_state();
        state.members.get_mut(&MemberIdx(1)).unwrap().verified = true;
        state.mode_locked = true;
        let welcome = HostMsg::Welcome {
            you: MemberIdx(1),
            state: state.clone(),
        };
        let mut d = FrameDecoder::<HostMsg>::speaking(v32);
        for msg in [welcome, HostMsg::State(state)] {
            d.push(&encode_frame_for(&msg, v32).unwrap());
            assert_eq!(d.next_msg(), Ok(Some(msg)));
        }
    }

    /// A `Hello` whose pass field holds `bytes`, as a peer that writes anything there sends it.
    fn hello_with_pass_bytes(bytes: &[u8]) -> Vec<u8> {
        let hello = GuestMsg::Hello {
            invite: invite(),
            name: "ann".into(),
            addr: relay(),
            avatar: Avatar::default(),
            listen_only: true,
            pass: None,
        };
        let mut body = to_body(&hello);
        assert_eq!(
            body.pop(),
            Some(0),
            "the pass comes last, and none is one zero"
        );
        body.extend(to_body(&Some(bytes.to_vec())));
        frame(&body)
    }

    #[test]
    fn a_hello_whose_pass_is_no_pass_still_reads_with_none() {
        let good = a_pass().to_bytes();
        let read = |bytes: &[u8]| {
            let mut d = FrameDecoder::<GuestMsg>::speaking(Version::V32);
            d.push(&hello_with_pass_bytes(bytes));
            match d.next_msg() {
                Ok(Some(GuestMsg::Hello {
                    name,
                    listen_only: true,
                    pass,
                    ..
                })) if name == "ann" => pass,
                other => panic!("{} bytes: {other:?}", bytes.len()),
            }
        };
        assert_eq!(read(&good), Some(a_pass()));
        assert_eq!(read(&[]), None);
        assert_eq!(read(&[0xa5; crate::pass::PASS_LEN]), None);
        assert_eq!(read(&good[..good.len() - 1]), None);
        let mut long = good.to_vec();
        long.push(0);
        assert_eq!(read(&long), None);
        long.resize(4096, 0);
        assert_eq!(read(&long), None);
    }
}
