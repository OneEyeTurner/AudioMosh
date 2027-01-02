//! The friend link: how one AudioMosh asks a friend's AudioMosh "are you in a room, and may I
//! join?" without a server in between.
//!
//! It is a protocol of its own, apart from the room's: its ALPN is [`ALPN`], and a connection
//! carries one bidirectional stream with one frame each way. A frame is a `u16` big-endian length
//! and then that many bytes, at most [`MAX_FRAME`]. Every frame starts with a kind byte, and every
//! kind has one exact length, so there is nothing optional and nothing trailing:
//!
//! ```text
//! Ask, 143 bytes
//!   0        1
//!   1..143   the asker's pass
//!
//! Answer with no room, 144 bytes
//!   0        2
//!   1..143   the answerer's pass
//! 143        0
//!
//! Answer in a room, 179 bytes
//!   0        2
//!   1..143   the answerer's pass
//! 143        1
//! 144..176   the host's tag: SHA-256 of b"audiomosh-friend-host-v1", the host's device key
//!            and the asker's device key
//! 176        headcount, at least 1
//! 177        capacity, at least the headcount
//! 178        walk in: 0 no, 1 yes, 2 ask the host
//!
//! Invite, 145 bytes
//!   0        3
//!   1..143   the host's pass
//! 143        headcount, at least 1
//! 144        capacity, at least the headcount and at most the most a room takes
//! ```
//!
//! A host sends an invite as the one frame of a connection and gets no frame back. The receiver
//! dials the connection's device key, so the frame names no host.
//!
//! A member of a room invites a friend of its own with three more kinds
//! (`docs/design/invite-friends.md`):
//!
//! ```text
//! Invite from a member, 177 bytes
//!   0        6
//!   1..143   the member's pass
//! 143..175   the host's tag, as in an Answer
//! 175        headcount, as in an Invite
//! 176        capacity, as in an Invite
//!
//! Fetch, 143 bytes
//!   0        7
//!   1..143   the friend's pass
//!
//! Code, 191 bytes
//!   0        8
//!   1..143   the member's pass
//! 143..175   the host's device key
//! 175..191   the invite token, never all zeros
//! ```
//!
//! The invite is sent as a host's is, and holds nothing secret. The friend sends a Fetch when they
//! press Join, and gets back a Code or a silent close. The Code is the one frame that carries a
//! host's device key.
//!
//! The watch is a second protocol, with the same frames, for a friend who stays connected. It is
//! on [`WATCH_ALPN`], or on [`WATCH2_ALPN`] between two apps that read kinds 6 to 8. The watcher
//! sends one Watch, the answerer sends its Answer, and then a Now for each change and as a
//! heartbeat:
//!
//! ```text
//! Watch, 143 bytes
//!   0        4
//!   1..143   the watcher's pass
//!
//! Now with no room, 2 bytes
//!   0        5
//!   1        0
//!
//! Now in a room, 37 bytes
//!   0        5
//!   1        1
//!   2..37    the tag, headcount, capacity and walk in, as in an Answer
//! ```
//!
//! Both sides present a pass. Each checks the other's against the device key the connection
//! proved ([`crate::pass::Pass::verify`]), and then looks the Discord id up in its own friends
//! list. The answerer sends no frame at all to anyone else ([`hear_ask`]), so a stranger gets no
//! room, no host and no Discord id from it. ARCHITECTURE.md (Security) lists what a connection
//! alone still tells it. The asker drops an answer from anyone else ([`hear_answer`]), so a device that
//! is not a friend's cannot put a room in the lobby.
//!
//! An answer never carries the host's device key. A guest answers friends its host never chose,
//! and a device key is permanent and dialable. The tag ([`HostTag`]) lets the asker recognize a
//! host whose key it already holds. For any other host it is an opaque name that stays the
//! same for this asker, so the asker can tell that room from another over time and no more. It
//! differs per asker, so two askers cannot compare notes.
//!
//! A pass replayed by someone else is useless: it names one device key, and QUIC proved the
//! connection's.

use std::collections::HashMap;

use sha2::{Digest, Sha256};

use crate::ids::{MemberIdx, PeerId};
use crate::invite::{ASKING, InviteToken};
use crate::pass::{DiscordId, PASS_LEN, Pass, PassError, ServiceKey, VerifiedPass};
use crate::room::RoomState;
use crate::wire::{MAX_MEMBERS, ON_KEY};

/// The friend link's protocol name. It takes a number from the room protocol's ladder so the two
/// never collide, but it is no version of the room protocol: [`crate::wire::ALPNS`] leaves it out.
pub const ALPN: &[u8] = b"audiomosh/33";

/// The watch's protocol name. An endpoint that lists [`ALPN`] lists this ahead of it, so a peer
/// that offers both gets the watch and a peer that offers one gets what it speaks.
pub const WATCH_ALPN: &[u8] = b"audiomosh/34";

/// The watch's second name: the same frames as [`WATCH_ALPN`], and picking it says this build
/// reads kinds 6 to 8. An endpoint lists it ahead of [`WATCH_ALPN`].
pub const WATCH2_ALPN: &[u8] = b"audiomosh/37";

/// The watch's third name: [`WATCH2_ALPN`], and picking it says this build also reads
/// [`WalkIn::AskWithCode`] in an Answer and a Now. Only a connection that settled on it is sent
/// that value, which an older build refuses as an unknown byte. An endpoint lists it first.
pub const WATCH3_ALPN: &[u8] = b"audiomosh/39";

/// The longest frame either side reads. The longest kind today is 191 bytes.
pub const MAX_FRAME: usize = 256;

const KIND_ASK: u8 = 1;
const KIND_ANSWER: u8 = 2;
const KIND_INVITE: u8 = 3;
const KIND_WATCH: u8 = 4;
const KIND_NOW: u8 = 5;
const KIND_MEMBER_INVITE: u8 = 6;
const KIND_FETCH: u8 = 7;
const KIND_CODE: u8 = 8;
const ASK_LEN: usize = 1 + PASS_LEN;
const ANSWER_IDLE_LEN: usize = 1 + PASS_LEN + 1;
const ANSWER_ROOM_LEN: usize = ANSWER_IDLE_LEN + ROOM_LEN;
const INVITE_LEN: usize = 1 + PASS_LEN + 2;
const WATCH_LEN: usize = 1 + PASS_LEN;
const MEMBER_INVITE_LEN: usize = 1 + PASS_LEN + 32 + 2;
const FETCH_LEN: usize = 1 + PASS_LEN;
const CODE_LEN: usize = 1 + PASS_LEN + 32 + 16;
const ROOM_LEN: usize = 32 + 3;
const NOW_IDLE_LEN: usize = 2;
const NOW_ROOM_LEN: usize = NOW_IDLE_LEN + ROOM_LEN;

/// May the asker enter the room without a link?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkIn {
    /// Not now: the room is full, or its host lets no friend walk in.
    No,
    /// The answerer hosts the room and its gate lets this asker in.
    Yes,
    /// The answerer is a guest, and only the host knows its own friends. The asker looks for the
    /// host's own answer among its friends ([`settle`]). A host that does not count the asker as
    /// a friend never answers, and then the asker may not walk in.
    AskHost,
    /// [`WalkIn::AskHost`] from a guest who holds its host's code for its members' friends right
    /// now: an asker who does not know the host can fetch the code from this guest and knock.
    /// Said only over [`WATCH3_ALPN`].
    AskWithCode,
}

/// Names a room's host to one asker without giving the host's device key away.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct HostTag(pub [u8; 32]);

impl HostTag {
    pub fn of(host: PeerId, asker: PeerId) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"audiomosh-friend-host-v1");
        hash.update(host.0);
        hash.update(asker.0);
        Self(hash.finalize().into())
    }
}

impl std::fmt::Debug for HostTag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HostTag({:02x}{:02x}..)", self.0[0], self.0[1])
    }
}

/// The room a friend is in, as its answer tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomNow {
    pub host: HostTag,
    pub headcount: u8,
    pub capacity: u8,
    pub walk_in: WalkIn,
}

impl RoomNow {
    pub fn has_space(&self) -> bool {
        self.headcount < self.capacity
    }
}

/// What `me` answers `asker` about the room it is in. `walk_in_open` is the host's own word that
/// the asker would pass its gate; a guest's answer never uses it. `says_code` is a guest's word
/// that it holds its host's code now, for an asker whose connection reads that; a host's answer
/// never uses it.
pub fn room_now(
    state: &RoomState,
    me: MemberIdx,
    asker: PeerId,
    walk_in_open: bool,
    says_code: bool,
) -> Option<RoomNow> {
    let host = state.members.get(&state.host)?.peer;
    let headcount = u8::try_from(state.members.len()).ok().filter(|n| *n > 0)?;
    let capacity = MAX_MEMBERS as u8;
    let walk_in = match (headcount < capacity, me == state.host) {
        (false, _) => WalkIn::No,
        (true, true) if walk_in_open => WalkIn::Yes,
        (true, true) => WalkIn::No,
        (true, false) if says_code => WalkIn::AskWithCode,
        (true, false) => WalkIn::AskHost,
    };
    Some(RoomNow {
        host: HostTag::of(host, asker),
        headcount,
        capacity,
        walk_in,
    })
}

/// The room a host invites a friend into, as its invite tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invite {
    /// Members in the room, the host among them.
    pub headcount: u8,
    /// The most members the room takes.
    pub capacity: u8,
}

/// The room a member invites a friend into, as its invite tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberInvite {
    /// The room's host, named to the friend the invite goes to.
    pub host: HostTag,
    pub headcount: u8,
    pub capacity: u8,
}

/// What a friend needs to knock at the host's door: the answer to a Fetch.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MemberCode {
    pub host: PeerId,
    pub token: InviteToken,
}

impl std::fmt::Debug for MemberCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MemberCode(..)")
    }
}

/// One frame of the friend link, parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    Ask { pass: Pass },
    Answer { pass: Pass, room: Option<RoomNow> },
    Invite { pass: Pass, invite: Invite },
    MemberInvite { pass: Pass, invite: MemberInvite },
    Fetch { pass: Pass },
    Code { pass: Pass, code: MemberCode },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("an empty frame")]
    Empty,
    #[error("unknown kind {0}")]
    Kind(u8),
    #[error("kind {kind} is never {len} bytes")]
    Length { kind: u8, len: usize },
    #[error("the pass does not parse: {0}")]
    Pass(PassError),
    #[error("unknown room byte {0}")]
    RoomByte(u8),
    #[error("a headcount of {headcount} in a room for {capacity}")]
    Headcount { headcount: u8, capacity: u8 },
    #[error("unknown walk-in byte {0}")]
    WalkIn(u8),
    #[error("a token no invite has")]
    ZeroToken,
}

impl Msg {
    /// Reads one frame's bytes, without the length before them. Checks the layout only: who sent
    /// it and whether its pass counts is for the `hear_` functions.
    pub fn parse(frame: &[u8]) -> Result<Self, FrameError> {
        let (&kind, rest) = frame.split_first().ok_or(FrameError::Empty)?;
        let wrong_len = FrameError::Length {
            kind,
            len: frame.len(),
        };
        let pass = |rest: &[u8]| Pass::parse(&rest[..PASS_LEN]).map_err(FrameError::Pass);
        match kind {
            KIND_ASK if frame.len() == ASK_LEN => Ok(Self::Ask { pass: pass(rest)? }),
            KIND_ASK => Err(wrong_len),
            KIND_ANSWER if frame.len() == ANSWER_IDLE_LEN || frame.len() == ANSWER_ROOM_LEN => {
                let pass = pass(rest)?;
                let room = match (rest[PASS_LEN], frame.len()) {
                    (0, ANSWER_IDLE_LEN) => None,
                    (1, ANSWER_ROOM_LEN) => Some(parse_room(&rest[PASS_LEN + 1..])?),
                    (0 | 1, _) => return Err(wrong_len),
                    (other, _) => return Err(FrameError::RoomByte(other)),
                };
                Ok(Self::Answer { pass, room })
            }
            KIND_ANSWER => Err(wrong_len),
            KIND_INVITE if frame.len() == INVITE_LEN => Ok(Self::Invite {
                pass: pass(rest)?,
                invite: parse_invite(&rest[PASS_LEN..])?,
            }),
            KIND_INVITE => Err(wrong_len),
            KIND_MEMBER_INVITE if frame.len() == MEMBER_INVITE_LEN => Ok(Self::MemberInvite {
                pass: pass(rest)?,
                invite: parse_member_invite(&rest[PASS_LEN..])?,
            }),
            KIND_MEMBER_INVITE => Err(wrong_len),
            KIND_FETCH if frame.len() == FETCH_LEN => Ok(Self::Fetch { pass: pass(rest)? }),
            KIND_FETCH => Err(wrong_len),
            KIND_CODE if frame.len() == CODE_LEN => Ok(Self::Code {
                pass: pass(rest)?,
                code: parse_code(&rest[PASS_LEN..])?,
            }),
            KIND_CODE => Err(wrong_len),
            other => Err(FrameError::Kind(other)),
        }
    }

    /// The bytes [`Msg::parse`] reads back.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(CODE_LEN);
        match self {
            Self::Ask { pass } => {
                out.push(KIND_ASK);
                out.extend_from_slice(&pass.to_bytes());
            }
            Self::Answer { pass, room } => {
                out.push(KIND_ANSWER);
                out.extend_from_slice(&pass.to_bytes());
                push_room(&mut out, room);
            }
            Self::Invite { pass, invite } => {
                out.push(KIND_INVITE);
                out.extend_from_slice(&pass.to_bytes());
                out.push(invite.headcount);
                out.push(invite.capacity);
            }
            Self::MemberInvite { pass, invite } => {
                out.push(KIND_MEMBER_INVITE);
                out.extend_from_slice(&pass.to_bytes());
                out.extend_from_slice(&invite.host.0);
                out.push(invite.headcount);
                out.push(invite.capacity);
            }
            Self::Fetch { pass } => {
                out.push(KIND_FETCH);
                out.extend_from_slice(&pass.to_bytes());
            }
            Self::Code { pass, code } => {
                out.push(KIND_CODE);
                out.extend_from_slice(&pass.to_bytes());
                out.extend_from_slice(&code.host.0);
                out.extend_from_slice(&code.token.0);
            }
        }
        out
    }
}

/// One frame that only the watch carries, parsed. The Answer between them is a [`Msg`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchMsg {
    Watch { pass: Pass },
    Now { room: Option<RoomNow> },
}

impl WatchMsg {
    /// Reads one frame's bytes, as [`Msg::parse`] does for the friend link's. Neither knows the
    /// other's kinds.
    pub fn parse(frame: &[u8]) -> Result<Self, FrameError> {
        let (&kind, rest) = frame.split_first().ok_or(FrameError::Empty)?;
        let wrong_len = FrameError::Length {
            kind,
            len: frame.len(),
        };
        match (kind, frame.len()) {
            (KIND_WATCH, WATCH_LEN) => {
                let pass = Pass::parse(rest).map_err(FrameError::Pass)?;
                Ok(Self::Watch { pass })
            }
            (KIND_NOW, NOW_IDLE_LEN | NOW_ROOM_LEN) => {
                let room = match (rest[0], frame.len()) {
                    (0, NOW_IDLE_LEN) => None,
                    (1, NOW_ROOM_LEN) => Some(parse_room(&rest[1..])?),
                    (0 | 1, _) => return Err(wrong_len),
                    (other, _) => return Err(FrameError::RoomByte(other)),
                };
                Ok(Self::Now { room })
            }
            (KIND_WATCH | KIND_NOW, _) => Err(wrong_len),
            (other, _) => Err(FrameError::Kind(other)),
        }
    }

    /// The bytes [`WatchMsg::parse`] reads back.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(WATCH_LEN);
        match self {
            Self::Watch { pass } => {
                out.push(KIND_WATCH);
                out.extend_from_slice(&pass.to_bytes());
            }
            Self::Now { room } => {
                out.push(KIND_NOW);
                push_room(&mut out, room);
            }
        }
        out
    }
}

/// The room part of an Answer or a Now: a byte that says whether there is one, then the room.
fn push_room(out: &mut Vec<u8>, room: &Option<RoomNow>) {
    out.push(u8::from(room.is_some()));
    if let Some(room) = room {
        out.extend_from_slice(&room.host.0);
        out.push(room.headcount);
        out.push(room.capacity);
        out.push(match room.walk_in {
            WalkIn::No => 0,
            WalkIn::Yes => 1,
            WalkIn::AskHost => 2,
            WalkIn::AskWithCode => 3,
        });
    }
}

fn parse_room(bytes: &[u8]) -> Result<RoomNow, FrameError> {
    let (host, tail) = bytes.split_at(32);
    let (headcount, capacity) = (tail[0], tail[1]);
    if headcount == 0 || headcount > capacity {
        return Err(FrameError::Headcount {
            headcount,
            capacity,
        });
    }
    let walk_in = match tail[2] {
        0 => WalkIn::No,
        1 => WalkIn::Yes,
        2 => WalkIn::AskHost,
        3 => WalkIn::AskWithCode,
        other => return Err(FrameError::WalkIn(other)),
    };
    Ok(RoomNow {
        host: HostTag(host.try_into().expect("32 bytes of the fixed layout")),
        headcount,
        capacity,
        walk_in,
    })
}

fn parse_invite(bytes: &[u8]) -> Result<Invite, FrameError> {
    let (headcount, capacity) = (bytes[0], bytes[1]);
    if headcount == 0 || headcount > capacity || usize::from(capacity) > MAX_MEMBERS {
        return Err(FrameError::Headcount {
            headcount,
            capacity,
        });
    }
    Ok(Invite {
        headcount,
        capacity,
    })
}

fn parse_member_invite(bytes: &[u8]) -> Result<MemberInvite, FrameError> {
    let (host, tail) = bytes.split_at(32);
    let Invite {
        headcount,
        capacity,
    } = parse_invite(tail)?;
    Ok(MemberInvite {
        host: HostTag(host.try_into().expect("32 bytes of the fixed layout")),
        headcount,
        capacity,
    })
}

fn parse_code(bytes: &[u8]) -> Result<MemberCode, FrameError> {
    let (host, token) = bytes.split_at(32);
    let token = InviteToken(token.try_into().expect("16 bytes of the fixed layout"));
    // Neither is an invite's: the first dials on a key, and the second asks as a friend.
    if token == ON_KEY || token == ASKING {
        return Err(FrameError::ZeroToken);
    }
    Ok(MemberCode {
        host: PeerId(host.try_into().expect("32 bytes of the fixed layout")),
        token,
    })
}

/// Why a frame from a peer counts for nothing. The link never tells the peer which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("{0}")]
    Frame(#[from] FrameError),
    #[error("a frame of another kind than the one expected here")]
    WrongKind,
    #[error("{0}")]
    Pass(#[from] PassError),
    #[error("not on the friends list")]
    NotAFriend,
}

/// The answerer's whole decision about one ask: `Ok` only when the frame is an ask, its pass
/// verifies for `from`, the device key the connection proved, and `is_friend` knows its Discord
/// id. On any `Err` the answerer sends nothing and closes.
pub fn hear_ask(
    frame: &[u8],
    from: &PeerId,
    keys: &[ServiceKey],
    is_friend: impl FnOnce(DiscordId) -> bool,
    now_ms: u64,
) -> Result<VerifiedPass, Refusal> {
    let Msg::Ask { pass } = Msg::parse(frame)? else {
        return Err(Refusal::WrongKind);
    };
    befriend(pass, from, keys, is_friend, now_ms)
}

/// The asker's whole decision about one answer: `Ok` only when the frame is an answer, its pass
/// verifies for `from`, the device key the asker dialed, and `is_friend` knows its Discord id.
pub fn hear_answer(
    frame: &[u8],
    from: &PeerId,
    keys: &[ServiceKey],
    is_friend: impl FnOnce(DiscordId) -> bool,
    now_ms: u64,
) -> Result<Heard, Refusal> {
    let Msg::Answer { pass, room } = Msg::parse(frame)? else {
        return Err(Refusal::WrongKind);
    };
    let who = befriend(pass, from, keys, is_friend, now_ms)?;
    Ok(Heard {
        who,
        room,
        member_invites: false,
    })
}

/// The answerer's whole decision about one watch: [`hear_ask`]'s rule on a Watch frame.
pub fn hear_watch(
    frame: &[u8],
    from: &PeerId,
    keys: &[ServiceKey],
    is_friend: impl FnOnce(DiscordId) -> bool,
    now_ms: u64,
) -> Result<VerifiedPass, Refusal> {
    let WatchMsg::Watch { pass } = WatchMsg::parse(frame)? else {
        return Err(Refusal::WrongKind);
    };
    befriend(pass, from, keys, is_friend, now_ms)
}

/// What a Now says of `who`, the answerer [`hear_answer`] checked at the start of this watch.
pub fn hear_now(frame: &[u8], who: VerifiedPass) -> Result<Heard, Refusal> {
    let WatchMsg::Now { room } = WatchMsg::parse(frame)? else {
        return Err(Refusal::WrongKind);
    };
    Ok(Heard {
        who,
        room,
        member_invites: false,
    })
}

/// The lobby's whole decision about one invite: `Ok` only when the frame is an invite, its pass
/// verifies for `from`, the device key the connection proved, and `is_friend` knows its Discord
/// id.
pub fn hear_invite(
    frame: &[u8],
    from: &PeerId,
    keys: &[ServiceKey],
    is_friend: impl FnOnce(DiscordId) -> bool,
    now_ms: u64,
) -> Result<(VerifiedPass, Invite), Refusal> {
    let Msg::Invite { pass, invite } = Msg::parse(frame)? else {
        return Err(Refusal::WrongKind);
    };
    Ok((befriend(pass, from, keys, is_friend, now_ms)?, invite))
}

/// [`hear_invite`]'s rule on an invite from a member.
pub fn hear_member_invite(
    frame: &[u8],
    from: &PeerId,
    keys: &[ServiceKey],
    is_friend: impl FnOnce(DiscordId) -> bool,
    now_ms: u64,
) -> Result<(VerifiedPass, MemberInvite), Refusal> {
    let Msg::MemberInvite { pass, invite } = Msg::parse(frame)? else {
        return Err(Refusal::WrongKind);
    };
    Ok((befriend(pass, from, keys, is_friend, now_ms)?, invite))
}

/// The member's whole decision about one fetch: [`hear_ask`]'s rule on a Fetch frame. Whether it
/// has a code to give is the caller's to say.
pub fn hear_fetch(
    frame: &[u8],
    from: &PeerId,
    keys: &[ServiceKey],
    is_friend: impl FnOnce(DiscordId) -> bool,
    now_ms: u64,
) -> Result<VerifiedPass, Refusal> {
    let Msg::Fetch { pass } = Msg::parse(frame)? else {
        return Err(Refusal::WrongKind);
    };
    befriend(pass, from, keys, is_friend, now_ms)
}

/// The friend's whole decision about the code it fetched: `Ok` only when the frame is a code, and
/// its pass verifies for `from`, the device key the friend dialed, and names `expected`, the
/// account that invited. Any other account is [`Refusal::NotAFriend`].
pub fn hear_code(
    frame: &[u8],
    from: &PeerId,
    keys: &[ServiceKey],
    expected: DiscordId,
    now_ms: u64,
) -> Result<MemberCode, Refusal> {
    let Msg::Code { pass, code } = Msg::parse(frame)? else {
        return Err(Refusal::WrongKind);
    };
    befriend(pass, from, keys, |who| who == expected, now_ms)?;
    Ok(code)
}

fn befriend(
    pass: Pass,
    from: &PeerId,
    keys: &[ServiceKey],
    is_friend: impl FnOnce(DiscordId) -> bool,
    now_ms: u64,
) -> Result<VerifiedPass, Refusal> {
    let verified = pass.verify(keys, from, now_ms)?;
    if !is_friend(verified.discord()) {
        return Err(Refusal::NotAFriend);
    }
    Ok(verified)
}

/// One friend's answer, checked by [`hear_answer`], or what its watch said since ([`hear_now`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heard {
    pub who: VerifiedPass,
    pub room: Option<RoomNow>,
    /// The friend's app reads a member's invite. No frame says so, only a watch that settled on
    /// [`WATCH2_ALPN`] or [`WATCH3_ALPN`], so [`hear_answer`] and [`hear_now`] leave it false for the caller to set.
    pub member_invites: bool,
}

/// A friend the lobby shows: one who answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub discord: DiscordId,
    pub device: PeerId,
    pub room: Option<SeenRoom>,
    /// This friend's app reads a member's invite.
    pub member_invites: bool,
}

/// The room a friend is in, with "ask the host" settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeenRoom {
    /// Groups the friends who are in one room. It means nothing outside this app.
    pub tag: HostTag,
    /// The host's device, when the host is a friend who answered too. Only then can this app
    /// dial the room.
    pub host: Option<PeerId>,
    pub headcount: u8,
    pub capacity: u8,
    /// The host itself told this app it may walk in.
    pub walk_in: bool,
    /// The friend is a guest who holds its host's code for its members' friends right now, so
    /// this app can fetch it and knock at a host it does not know.
    pub gives_code: bool,
}

/// Turns the answers the lobby holds into what it shows. `me` is this app's own device, the
/// asker in every tag. A guest's "ask the host" counts as a yes only when that host is a friend
/// who answered too, says it hosts that room and says yes itself. This app never asks a host who
/// is no friend of its own: that would hand its pass to a stranger.
pub fn settle(heard: &[Heard], me: PeerId) -> Vec<Seen> {
    // Each answerer that hosts the room it is in, with its own word on walking in.
    let hosts: Vec<(HostTag, PeerId, bool)> = heard
        .iter()
        .filter_map(|h| {
            let (device, room) = (h.who.device(), h.room?);
            let hosts_it = room.host == HostTag::of(device, me);
            hosts_it.then_some((room.host, device, room.walk_in == WalkIn::Yes))
        })
        .collect();
    heard
        .iter()
        .map(|h| Seen {
            discord: h.who.discord(),
            device: h.who.device(),
            member_invites: h.member_invites,
            room: h.room.map(|r| {
                let host = hosts.iter().find(|(tag, ..)| *tag == r.host);
                SeenRoom {
                    tag: r.host,
                    host: host.map(|(_, device, _)| *device),
                    headcount: r.headcount,
                    capacity: r.capacity,
                    walk_in: r.walk_in != WalkIn::No && host.is_some_and(|(.., yes)| *yes),
                    gives_code: r.walk_in == WalkIn::AskWithCode,
                }
            }),
        })
        .collect()
}

/// Asks one device may make before it waits: a lobby asks every 20 s, and a reconnect or two must
/// not lock a friend out.
pub const ASK_BURST: u32 = 4;
/// One more ask is allowed every this long.
pub const ASK_EVERY_MS: u64 = 15_000;
/// How many devices the limiter remembers. Past it, a device it does not know is refused until
/// an old one has earned its whole burst back, so a flood of new keys cannot grow the table.
pub const MAX_ASKERS: usize = 1024;

/// Limits asks per device key, counted before the pass is checked, so a peer cannot make this
/// app verify signatures as fast as it can send them.
#[derive(Debug, Default)]
pub struct AskLimiter {
    /// For each device, when its bucket is full again. Tokens are time: an ask costs
    /// [`ASK_EVERY_MS`] of it.
    full_at_ms: HashMap<PeerId, u64>,
}

impl AskLimiter {
    /// Counts one ask from `peer` at `now_ms`, and says whether to hear it.
    pub fn allow(&mut self, peer: PeerId, now_ms: u64) -> bool {
        let window = u64::from(ASK_BURST) * ASK_EVERY_MS;
        if !self.full_at_ms.contains_key(&peer) && self.full_at_ms.len() >= MAX_ASKERS {
            self.full_at_ms.retain(|_, full_at| *full_at > now_ms);
            if self.full_at_ms.len() >= MAX_ASKERS {
                return false;
            }
        }
        let full_at = self.full_at_ms.entry(peer).or_insert(now_ms);
        let after = (*full_at).max(now_ms) + ASK_EVERY_MS;
        if after > now_ms + window {
            return false;
        }
        *full_at = after;
        true
    }
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;
    use crate::avatar::Avatar;
    use crate::ids::PeerAddr;
    use crate::pass::{KeyId, PASS_LIFETIME_MS};
    use crate::room::{Profile, join};

    const NOW: u64 = 1_800_000_000_000;
    const ADA: u64 = 80_351_110_224_678_912;
    const BIX: u64 = 80_351_110_224_678_913;

    fn service() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    fn pinned() -> [ServiceKey; 1] {
        [ServiceKey {
            id: KeyId(1),
            public: service().verifying_key().to_bytes(),
        }]
    }

    fn device(seed: u8) -> PeerId {
        PeerId(
            SigningKey::from_bytes(&[seed; 32])
                .verifying_key()
                .to_bytes(),
        )
    }

    fn pass_signed_by(key: &SigningKey, discord: u64, device: PeerId, issued: u64) -> Pass {
        Pass::sign_with(
            KeyId(1),
            discord,
            device,
            issued,
            issued + PASS_LIFETIME_MS,
            |m| key.sign(m).to_bytes(),
        )
        .unwrap()
    }

    fn pass(discord: u64, device: PeerId) -> Pass {
        pass_signed_by(&service(), discord, device, NOW)
    }

    fn ask(discord: u64, device: PeerId) -> Vec<u8> {
        Msg::Ask {
            pass: pass(discord, device),
        }
        .to_bytes()
    }

    /// The asker in every test.
    fn me() -> PeerId {
        device(9)
    }

    fn room() -> RoomNow {
        RoomNow {
            host: HostTag::of(device(3), me()),
            headcount: 3,
            capacity: 16,
            walk_in: WalkIn::Yes,
        }
    }

    const INVITE: Invite = Invite {
        headcount: 2,
        capacity: 8,
    };

    fn invite(discord: u64, device: PeerId) -> Vec<u8> {
        Msg::Invite {
            pass: pass(discord, device),
            invite: INVITE,
        }
        .to_bytes()
    }

    const MEMBER_INVITE: MemberInvite = MemberInvite {
        host: HostTag([5; 32]),
        headcount: 3,
        capacity: 16,
    };

    fn code() -> MemberCode {
        MemberCode {
            host: device(3),
            token: InviteToken([0xab; 16]),
        }
    }

    fn member_invite(pass: Pass) -> Vec<u8> {
        let invite = MEMBER_INVITE;
        Msg::MemberInvite { pass, invite }.to_bytes()
    }

    fn fetch(pass: Pass) -> Vec<u8> {
        Msg::Fetch { pass }.to_bytes()
    }

    fn code_frame(pass: Pass) -> Vec<u8> {
        let code = code();
        Msg::Code { pass, code }.to_bytes()
    }

    fn friend_id(discord: u64) -> DiscordId {
        VerifiedPass::for_test(discord, device(1), NOW).discord()
    }

    fn only(friend: u64) -> impl FnOnce(DiscordId) -> bool {
        move |id| id.get() == friend
    }

    #[test]
    fn every_message_reads_back_as_written() {
        let pass = pass(ADA, device(1));
        let mut msgs = vec![Msg::Ask { pass }, Msg::Answer { pass, room: None }];
        for walk_in in [
            WalkIn::No,
            WalkIn::Yes,
            WalkIn::AskHost,
            WalkIn::AskWithCode,
        ] {
            let room = Some(RoomNow { walk_in, ..room() });
            msgs.push(Msg::Answer { pass, room });
        }
        for (headcount, capacity) in [(1, 1), (2, 8), (16, 16)] {
            let invite = Invite {
                headcount,
                capacity,
            };
            msgs.push(Msg::Invite { pass, invite });
        }
        for (headcount, capacity) in [(1, 1), (2, 8), (16, 16)] {
            let invite = MemberInvite {
                headcount,
                capacity,
                ..MEMBER_INVITE
            };
            msgs.push(Msg::MemberInvite { pass, invite });
        }
        msgs.push(Msg::Fetch { pass });
        msgs.push(Msg::Code { pass, code: code() });
        for msg in msgs {
            let bytes = msg.to_bytes();
            assert!(bytes.len() <= MAX_FRAME);
            assert_eq!(Msg::parse(&bytes), Ok(msg));
        }
    }

    #[test]
    fn a_friend_with_a_pass_for_its_own_device_is_heard() {
        let heard = hear_ask(&ask(ADA, device(1)), &device(1), &pinned(), only(ADA), NOW).unwrap();
        assert_eq!(heard.discord().get(), ADA);
        assert_eq!(heard.device(), device(1));
    }

    #[test]
    fn a_stranger_with_a_valid_pass_is_refused() {
        let heard = hear_ask(&ask(BIX, device(2)), &device(2), &pinned(), only(ADA), NOW);
        assert_eq!(heard, Err(Refusal::NotAFriend));
    }

    #[test]
    fn a_friends_pass_replayed_from_another_device_is_refused() {
        let heard = hear_ask(&ask(ADA, device(1)), &device(2), &pinned(), only(ADA), NOW);
        assert_eq!(heard, Err(Refusal::Pass(PassError::WrongDevice)));
    }

    #[test]
    fn a_pass_the_service_did_not_sign_is_refused() {
        let forger = SigningKey::from_bytes(&[8; 32]);
        let forged = Msg::Ask {
            pass: pass_signed_by(&forger, ADA, device(1), NOW),
        };
        let heard = hear_ask(&forged.to_bytes(), &device(1), &pinned(), only(ADA), NOW);
        assert_eq!(heard, Err(Refusal::Pass(PassError::BadSignature)));
    }

    #[test]
    fn an_expired_pass_is_refused() {
        let old = Msg::Ask {
            pass: pass_signed_by(&service(), ADA, device(1), NOW - 2 * PASS_LIFETIME_MS),
        };
        let heard = hear_ask(&old.to_bytes(), &device(1), &pinned(), only(ADA), NOW);
        assert_eq!(heard, Err(Refusal::Pass(PassError::Expired)));
    }

    #[test]
    fn an_answer_is_no_ask_and_an_ask_is_no_answer() {
        let answer = Msg::Answer {
            pass: pass(ADA, device(1)),
            room: None,
        };
        let heard = hear_ask(&answer.to_bytes(), &device(1), &pinned(), only(ADA), NOW);
        assert_eq!(heard, Err(Refusal::WrongKind));
        let heard = hear_answer(&ask(ADA, device(1)), &device(1), &pinned(), only(ADA), NOW);
        assert_eq!(heard, Err(Refusal::WrongKind));
    }

    #[test]
    fn an_answer_counts_only_from_a_friend_on_the_dialed_device() {
        let answer = Msg::Answer {
            pass: pass(ADA, device(1)),
            room: Some(room()),
        }
        .to_bytes();
        let heard = hear_answer(&answer, &device(1), &pinned(), only(ADA), NOW).unwrap();
        assert_eq!((heard.who.discord().get(), heard.room), (ADA, Some(room())));
        assert_eq!(
            hear_answer(&answer, &device(1), &pinned(), only(BIX), NOW),
            Err(Refusal::NotAFriend)
        );
        assert_eq!(
            hear_answer(&answer, &device(2), &pinned(), only(ADA), NOW),
            Err(Refusal::Pass(PassError::WrongDevice))
        );
    }

    #[test]
    fn frames_of_any_other_shape_are_refused() {
        let good = Msg::Answer {
            pass: pass(ADA, device(1)),
            room: Some(room()),
        }
        .to_bytes();
        assert_eq!(Msg::parse(&[]), Err(FrameError::Empty));
        assert_eq!(Msg::parse(&[9; 143]), Err(FrameError::Kind(9)));
        let ask = ask(ADA, device(1));
        for len in [1, ask.len() - 1] {
            assert_eq!(
                Msg::parse(&ask[..len]),
                Err(FrameError::Length { kind: 1, len })
            );
        }
        let mut long = ask.clone();
        long.push(0);
        assert!(matches!(
            Msg::parse(&long),
            Err(FrameError::Length { kind: 1, len: 144 })
        ));
        let mut bad_pass = ask;
        bad_pass[1] ^= 1;
        assert_eq!(
            Msg::parse(&bad_pass),
            Err(FrameError::Pass(PassError::Domain))
        );
        // An idle answer that claims a room, and a room answer that claims none.
        let mut claims_room = good[..ANSWER_IDLE_LEN].to_vec();
        claims_room[PASS_LEN + 1] = 1;
        assert!(matches!(
            Msg::parse(&claims_room),
            Err(FrameError::Length { kind: 2, .. })
        ));
        let mut claims_none = good.clone();
        claims_none[PASS_LEN + 1] = 0;
        assert!(matches!(
            Msg::parse(&claims_none),
            Err(FrameError::Length { kind: 2, .. })
        ));
        let with = |at: usize, byte: u8| {
            let mut bytes = good.clone();
            bytes[at] = byte;
            Msg::parse(&bytes)
        };
        assert_eq!(with(PASS_LEN + 1, 2), Err(FrameError::RoomByte(2)));
        assert_eq!(
            with(176, 0),
            Err(FrameError::Headcount {
                headcount: 0,
                capacity: 16
            })
        );
        assert_eq!(
            with(176, 17),
            Err(FrameError::Headcount {
                headcount: 17,
                capacity: 16
            })
        );
        assert_eq!(with(178, 4), Err(FrameError::WalkIn(4)));
    }

    #[test]
    fn a_friends_invite_is_heard() {
        let frame = invite(ADA, device(1));
        assert_eq!((frame.len(), frame[0]), (145, 3));
        let (who, told) = hear_invite(&frame, &device(1), &pinned(), only(ADA), NOW).unwrap();
        assert_eq!((who.discord().get(), who.device()), (ADA, device(1)));
        assert_eq!(told, INVITE);
    }

    #[test]
    fn an_invite_counts_only_from_a_friend_with_a_good_pass() {
        let hear = |frame: &[u8], from: PeerId| {
            hear_invite(frame, &from, &pinned(), only(ADA), NOW).map(drop)
        };
        let signed = |key: &SigningKey, issued: u64| {
            Msg::Invite {
                pass: pass_signed_by(key, ADA, device(1), issued),
                invite: INVITE,
            }
            .to_bytes()
        };
        assert_eq!(
            hear(&invite(ADA, device(1)), device(2)),
            Err(Refusal::Pass(PassError::WrongDevice))
        );
        assert_eq!(
            hear(&signed(&service(), NOW - 2 * PASS_LIFETIME_MS), device(1)),
            Err(Refusal::Pass(PassError::Expired))
        );
        let forger = SigningKey::from_bytes(&[8; 32]);
        assert_eq!(
            hear(&signed(&forger, NOW), device(1)),
            Err(Refusal::Pass(PassError::BadSignature))
        );
        assert_eq!(
            hear(&invite(BIX, device(2)), device(2)),
            Err(Refusal::NotAFriend)
        );
    }

    #[test]
    fn an_invite_of_any_other_shape_is_refused() {
        let good = invite(ADA, device(1));
        let mut long = good.clone();
        long.push(0);
        for bytes in [&good[..1], &good[..ASK_LEN], &good[..INVITE_LEN - 1], &long] {
            assert_eq!(
                Msg::parse(bytes),
                Err(FrameError::Length {
                    kind: 3,
                    len: bytes.len()
                })
            );
        }
        for (headcount, capacity) in [(0, 8), (9, 8), (0, 0), (1, 17), (17, 17)] {
            let mut bytes = good.clone();
            bytes[ASK_LEN..].copy_from_slice(&[headcount, capacity]);
            assert_eq!(
                Msg::parse(&bytes),
                Err(FrameError::Headcount {
                    headcount,
                    capacity
                })
            );
        }
    }

    #[test]
    fn an_invite_is_no_ask_or_answer_and_neither_is_an_invite() {
        let frame = invite(ADA, device(1));
        let heard = hear_ask(&frame, &device(1), &pinned(), only(ADA), NOW);
        assert_eq!(heard, Err(Refusal::WrongKind));
        let heard = hear_answer(&frame, &device(1), &pinned(), only(ADA), NOW);
        assert_eq!(heard, Err(Refusal::WrongKind));
        let answer = Msg::Answer {
            pass: pass(ADA, device(1)),
            room: Some(room()),
        };
        for frame in [ask(ADA, device(1)), answer.to_bytes()] {
            let heard = hear_invite(&frame, &device(1), &pinned(), only(ADA), NOW);
            assert_eq!(heard, Err(Refusal::WrongKind));
        }
    }

    type Write = fn(Pass) -> Vec<u8>;
    /// A frame through its `hear_`, giving the account it was believed as. The friend is Ada.
    type Hear = fn(&[u8], PeerId, u64) -> Result<u64, Refusal>;

    /// Each of a member invite's three frames, with its own `hear_`.
    const MEMBER_FRAMES: [(Write, Hear); 3] = [
        (member_invite, |frame, from, now| {
            hear_member_invite(frame, &from, &pinned(), only(ADA), now)
                .map(|(who, _)| who.discord().get())
        }),
        (fetch, |frame, from, now| {
            hear_fetch(frame, &from, &pinned(), only(ADA), now).map(|who| who.discord().get())
        }),
        (code_frame, |frame, from, now| {
            hear_code(frame, &from, &pinned(), friend_id(ADA), now).map(|_| ADA)
        }),
    ];

    #[test]
    fn a_members_invite_a_fetch_and_a_code_are_heard() {
        let pass = pass(ADA, device(1));
        let frames = [member_invite(pass), fetch(pass), code_frame(pass)];
        assert_eq!(
            frames.each_ref().map(|f| (f.len(), f[0])),
            [(177, 6), (143, 7), (191, 8)]
        );
        let (who, told) =
            hear_member_invite(&frames[0], &device(1), &pinned(), only(ADA), NOW).unwrap();
        assert_eq!((who.discord().get(), who.device()), (ADA, device(1)));
        assert_eq!(told, MEMBER_INVITE);
        let who = hear_fetch(&frames[1], &device(1), &pinned(), only(ADA), NOW).unwrap();
        assert_eq!((who.discord().get(), who.device()), (ADA, device(1)));
        let told = hear_code(&frames[2], &device(1), &pinned(), friend_id(ADA), NOW);
        assert_eq!(told, Ok(code()));
    }

    #[test]
    fn a_members_frames_count_only_from_the_friend_with_a_good_pass() {
        let forger = SigningKey::from_bytes(&[8; 32]);
        for (frame, hear) in MEMBER_FRAMES {
            let good = frame(pass(ADA, device(1)));
            assert_eq!(hear(&good, device(1), NOW), Ok(ADA));
            assert_eq!(
                hear(&good, device(2), NOW),
                Err(Refusal::Pass(PassError::WrongDevice))
            );
            assert_eq!(
                hear(&good, device(1), NOW + 2 * PASS_LIFETIME_MS),
                Err(Refusal::Pass(PassError::Expired))
            );
            let forged = frame(pass_signed_by(&forger, ADA, device(1), NOW));
            assert_eq!(
                hear(&forged, device(1), NOW),
                Err(Refusal::Pass(PassError::BadSignature))
            );
            // Bix: no friend of the receiver, and not the account that invited.
            assert_eq!(
                hear(&frame(pass(BIX, device(2))), device(2), NOW),
                Err(Refusal::NotAFriend)
            );
        }
    }

    #[test]
    fn a_members_frame_counts_only_where_it_is_expected() {
        let pass = pass(ADA, device(1));
        let answer = Msg::Answer { pass, room: None };
        let others = [
            ask(ADA, device(1)),
            answer.to_bytes(),
            invite(ADA, device(1)),
        ];
        for (at, (frame, hear)) in MEMBER_FRAMES.into_iter().enumerate() {
            let own = frame(pass);
            let elsewhere = MEMBER_FRAMES
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != at)
                .map(|(_, (frame, _))| frame(pass));
            for frame in others.iter().cloned().chain(elsewhere) {
                assert_eq!(hear(&frame, device(1), NOW), Err(Refusal::WrongKind));
            }
            let heard = hear_ask(&own, &device(1), &pinned(), only(ADA), NOW);
            assert_eq!(heard, Err(Refusal::WrongKind));
            let heard = hear_answer(&own, &device(1), &pinned(), only(ADA), NOW);
            assert_eq!(heard, Err(Refusal::WrongKind));
            let heard = hear_invite(&own, &device(1), &pinned(), only(ADA), NOW);
            assert_eq!(heard, Err(Refusal::WrongKind));
        }
    }

    #[test]
    fn a_members_frame_of_any_other_length_is_refused() {
        for (kind, right) in [(6, 177), (7, 143), (8, 191)] {
            for len in (1..=MAX_FRAME).filter(|len| *len != right) {
                assert_eq!(
                    Msg::parse(&vec![kind; len]),
                    Err(FrameError::Length { kind, len })
                );
            }
        }
    }

    #[test]
    fn a_members_invite_keeps_the_headcount_rule_of_a_hosts() {
        let good = member_invite(pass(ADA, device(1)));
        for (headcount, capacity) in [(0, 8), (9, 8), (0, 0), (1, 17), (17, 17)] {
            let mut bytes = good.clone();
            bytes[175..].copy_from_slice(&[headcount, capacity]);
            assert_eq!(
                Msg::parse(&bytes),
                Err(FrameError::Headcount {
                    headcount,
                    capacity
                })
            );
        }
    }

    #[test]
    fn a_code_with_a_token_of_zeros_is_refused() {
        let mut bytes = code_frame(pass(ADA, device(1)));
        bytes[175..].fill(0);
        assert_eq!(Msg::parse(&bytes), Err(FrameError::ZeroToken));
        bytes[190] = 1;
        assert!(Msg::parse(&bytes).is_ok());
    }

    #[test]
    fn a_code_never_prints_its_token() {
        assert_eq!(format!("{:?}", code()), "MemberCode(..)");
        let msg = Msg::Code {
            pass: pass(ADA, device(1)),
            code: code(),
        };
        assert!(format!("{msg:?}").ends_with("code: MemberCode(..) }"));
    }

    #[test]
    fn only_a_friend_whose_watch_said_so_takes_a_members_invite() {
        let old = heard(ADA, 1, None);
        let new = Heard {
            member_invites: true,
            ..heard(BIX, 2, None)
        };
        let seen: Vec<_> = settle(&[old, new], me())
            .iter()
            .map(|s| (s.discord.get(), s.member_invites))
            .collect();
        assert_eq!(seen, [(ADA, false), (BIX, true)]);
    }

    fn watch(discord: u64, device: PeerId) -> Vec<u8> {
        WatchMsg::Watch {
            pass: pass(discord, device),
        }
        .to_bytes()
    }

    #[test]
    fn a_watch_and_a_now_read_back_as_written() {
        let pass = pass(ADA, device(1));
        let mut msgs = vec![
            (WatchMsg::Watch { pass }, 143, 4),
            (WatchMsg::Now { room: None }, 2, 5),
        ];
        for walk_in in [
            WalkIn::No,
            WalkIn::Yes,
            WalkIn::AskHost,
            WalkIn::AskWithCode,
        ] {
            let room = Some(RoomNow { walk_in, ..room() });
            msgs.push((WatchMsg::Now { room }, 37, 5));
        }
        for (msg, len, kind) in msgs {
            let bytes = msg.to_bytes();
            assert_eq!((bytes.len(), bytes[0]), (len, kind));
            assert_eq!(WatchMsg::parse(&bytes), Ok(msg));
        }
    }

    #[test]
    fn a_watch_frame_of_any_other_shape_is_refused() {
        assert_eq!(WatchMsg::parse(&[]), Err(FrameError::Empty));
        for (kind, right) in [(4, &[143][..]), (5, &[2, 37])] {
            for len in (1..=MAX_FRAME).filter(|len| !right.contains(len)) {
                assert_eq!(
                    WatchMsg::parse(&vec![kind; len]),
                    Err(FrameError::Length { kind, len })
                );
            }
        }
        // A Now that claims a room it does not carry, and one that carries a room it denies.
        assert_eq!(
            WatchMsg::parse(&[5, 1]),
            Err(FrameError::Length { kind: 5, len: 2 })
        );
        let good = WatchMsg::Now { room: Some(room()) }.to_bytes();
        let with = |at: usize, byte: u8| {
            let mut bytes = good.clone();
            bytes[at] = byte;
            WatchMsg::parse(&bytes)
        };
        assert_eq!(with(1, 0), Err(FrameError::Length { kind: 5, len: 37 }));
        assert_eq!(with(1, 2), Err(FrameError::RoomByte(2)));
        assert_eq!(WatchMsg::parse(&[5, 9]), Err(FrameError::RoomByte(9)));
        for headcount in [0, 17] {
            let capacity = 16;
            assert_eq!(
                with(34, headcount),
                Err(FrameError::Headcount {
                    headcount,
                    capacity
                })
            );
        }
        assert_eq!(with(36, 4), Err(FrameError::WalkIn(4)));
        let mut bad_pass = watch(ADA, device(1));
        bad_pass[1] ^= 1;
        assert_eq!(
            WatchMsg::parse(&bad_pass),
            Err(FrameError::Pass(PassError::Domain))
        );
    }

    #[test]
    fn the_friend_link_and_the_watch_refuse_each_others_kinds() {
        let now = WatchMsg::Now { room: Some(room()) }.to_bytes();
        for frame in [watch(ADA, device(1)), now] {
            assert_eq!(Msg::parse(&frame), Err(FrameError::Kind(frame[0])));
        }
        let answer = Msg::Answer {
            pass: pass(ADA, device(1)),
            room: None,
        };
        for frame in [
            ask(ADA, device(1)),
            answer.to_bytes(),
            invite(ADA, device(1)),
            member_invite(pass(ADA, device(1))),
            fetch(pass(ADA, device(1))),
            code_frame(pass(ADA, device(1))),
        ] {
            assert_eq!(WatchMsg::parse(&frame), Err(FrameError::Kind(frame[0])));
        }
    }

    #[test]
    fn a_watch_counts_only_from_a_friend_with_a_good_pass() {
        let hear = |frame: &[u8], from: PeerId, now: u64| {
            hear_watch(frame, &from, &pinned(), only(ADA), now).map(|who| who.discord().get())
        };
        let good = watch(ADA, device(1));
        assert_eq!(hear(&good, device(1), NOW), Ok(ADA));
        assert_eq!(
            hear(&good, device(2), NOW),
            Err(Refusal::Pass(PassError::WrongDevice))
        );
        assert_eq!(
            hear(&good, device(1), NOW + 2 * PASS_LIFETIME_MS),
            Err(Refusal::Pass(PassError::Expired))
        );
        assert_eq!(
            hear(&watch(BIX, device(2)), device(2), NOW),
            Err(Refusal::NotAFriend)
        );
        let now = WatchMsg::Now { room: None }.to_bytes();
        assert_eq!(hear(&now, device(1), NOW), Err(Refusal::WrongKind));
    }

    #[test]
    fn a_now_replaces_the_room_of_the_friend_who_answered() {
        let who = heard(ADA, 1, None).who;
        let now = WatchMsg::Now { room: Some(room()) }.to_bytes();
        let told = Heard {
            who,
            room: Some(room()),
            member_invites: false,
        };
        assert_eq!(hear_now(&now, who), Ok(told));
        assert_eq!(
            hear_now(&watch(ADA, device(1)), who),
            Err(Refusal::WrongKind)
        );
    }

    #[test]
    fn a_device_gets_its_burst_and_then_one_ask_per_interval() {
        let mut limiter = AskLimiter::default();
        let peer = device(1);
        for _ in 0..ASK_BURST {
            assert!(limiter.allow(peer, NOW));
        }
        assert!(!limiter.allow(peer, NOW));
        assert!(!limiter.allow(peer, NOW + ASK_EVERY_MS - 1));
        assert!(limiter.allow(peer, NOW + ASK_EVERY_MS));
        assert!(!limiter.allow(peer, NOW + ASK_EVERY_MS));
        // Another device has its own bucket.
        assert!(limiter.allow(device(2), NOW));
    }

    #[test]
    fn refused_asks_cost_nothing_so_a_flood_does_not_extend_the_wait() {
        let mut limiter = AskLimiter::default();
        let peer = device(1);
        for _ in 0..ASK_BURST {
            assert!(limiter.allow(peer, NOW));
        }
        for ms in 0..1000 {
            assert!(!limiter.allow(peer, NOW + ms));
        }
        assert!(limiter.allow(peer, NOW + ASK_EVERY_MS));
    }

    #[test]
    fn the_table_is_bounded_and_frees_devices_that_went_quiet() {
        let mut limiter = AskLimiter::default();
        let peer = |n: usize| {
            let mut key = [0; 32];
            key[..8].copy_from_slice(&(n as u64).to_be_bytes());
            PeerId(key)
        };
        for n in 0..MAX_ASKERS {
            assert!(limiter.allow(peer(n), NOW));
        }
        assert!(!limiter.allow(peer(MAX_ASKERS), NOW));
        assert!(limiter.allow(peer(0), NOW), "a known device still asks");
        assert!(limiter.allow(peer(MAX_ASKERS), NOW + ASK_EVERY_MS));
        assert!(limiter.full_at_ms.len() <= MAX_ASKERS);
    }

    fn heard(discord: u64, seed: u8, room: Option<RoomNow>) -> Heard {
        let answer = Msg::Answer {
            pass: pass(discord, device(seed)),
            room,
        };
        hear_answer(&answer.to_bytes(), &device(seed), &pinned(), |_| true, NOW).unwrap()
    }

    fn in_room(host: u8, walk_in: WalkIn) -> Option<RoomNow> {
        Some(RoomNow {
            host: HostTag::of(device(host), me()),
            walk_in,
            ..room()
        })
    }

    fn walk_ins(heard: &[Heard]) -> Vec<Option<bool>> {
        settle(heard, me())
            .iter()
            .map(|s| s.room.map(|r| r.walk_in))
            .collect()
    }

    #[test]
    fn a_guests_room_is_open_only_when_its_host_is_a_friend_who_says_yes() {
        let guest = heard(ADA, 1, in_room(2, WalkIn::AskHost));
        assert_eq!(walk_ins(&[guest]), [Some(false)], "the host never answered");
        let host_yes = heard(BIX, 2, in_room(2, WalkIn::Yes));
        assert_eq!(walk_ins(&[guest, host_yes]), [Some(true), Some(true)]);
        let host_no = heard(BIX, 2, in_room(2, WalkIn::No));
        assert_eq!(walk_ins(&[guest, host_no]), [Some(false), Some(false)]);
        let idle = heard(BIX, 2, None);
        assert_eq!(walk_ins(&[guest, idle]), [Some(false), None]);
    }

    #[test]
    fn a_yes_counts_only_from_the_host_itself() {
        // A guest that says yes for a room it does not host, and a friend that vouches for
        // another host's room.
        let liar = heard(ADA, 1, in_room(2, WalkIn::Yes));
        let other = heard(BIX, 3, in_room(3, WalkIn::Yes));
        let guest = heard(ADA, 4, in_room(2, WalkIn::AskHost));
        assert_eq!(
            walk_ins(&[liar, other, guest]),
            [Some(false), Some(true), Some(false)]
        );
    }

    fn state(members: usize) -> RoomState {
        let mut state = RoomState::default();
        for i in 0..members {
            let profile = Profile::new(format!("m{i}"), Avatar::default());
            join(
                &mut state,
                device(i as u8 + 1),
                profile,
                PeerAddr::default(),
            )
            .unwrap();
        }
        state
    }

    #[test]
    fn a_host_says_yes_only_with_space_and_an_open_gate() {
        let told = room_now(&state(3), MemberIdx(0), me(), true, false).unwrap();
        assert_eq!(
            told,
            RoomNow {
                host: HostTag::of(device(1), me()),
                headcount: 3,
                capacity: 16,
                walk_in: WalkIn::Yes
            }
        );
        let shut = room_now(&state(3), MemberIdx(0), me(), false, false).unwrap();
        assert_eq!(shut.walk_in, WalkIn::No);
        let full = room_now(&state(MAX_MEMBERS), MemberIdx(0), me(), true, false).unwrap();
        assert_eq!((full.walk_in, full.has_space()), (WalkIn::No, false));
    }

    #[test]
    fn a_guest_names_the_host_and_sends_the_asker_to_it() {
        let told = room_now(&state(3), MemberIdx(2), me(), true, false).unwrap();
        assert_eq!(
            (told.host, told.walk_in),
            (HostTag::of(device(1), me()), WalkIn::AskHost)
        );
        assert_ne!(
            told.host,
            HostTag::of(device(1), device(8)),
            "another asker sees another tag"
        );
        assert_ne!(told.host.0, device(1).0, "the key itself is never sent");
        let full = room_now(&state(MAX_MEMBERS), MemberIdx(2), me(), true, false).unwrap();
        assert_eq!(full.walk_in, WalkIn::No);
    }

    #[test]
    fn a_state_without_its_host_gives_no_answer() {
        assert_eq!(
            room_now(&RoomState::default(), MemberIdx(0), me(), true, false),
            None
        );
    }
}
