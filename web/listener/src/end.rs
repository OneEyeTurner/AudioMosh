//! Why the page's time in a room ended, or did not: each case means what it means to the app's
//! guest (`mosh-engine`'s `guest.rs`).

use iroh::endpoint::{ConnectionError, TransportErrorCode};
use mosh_core::ids::MemberIdx;
use mosh_core::migrate::Answer;
use mosh_core::room::{Reject, RoomState};
use mosh_core::wire::{
    CLOSE_KICKED, CLOSE_MOVED, CLOSE_PROTOCOL, CLOSE_REPLACED, CLOSE_ROOM_ENDED,
    CLOSE_UNKNOWN_INVITE,
};

/// TLS alert 120, `no_application_protocol`: the host speaks no version this page speaks.
const NO_ALPN: u8 = 120;

const CLOSED: &str = "The host closed the connection.";

/// What the `ended` event says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reason {
    Left,
    Kicked,
    RoomEnded,
    /// Any refusal without a reason of its own, with a sentence for the person.
    Refused(String),
    InviteExpired,
    InviteUsedUp,
    InviteUnknown,
    NotAdmitted,
    Lost,
    /// No relay the page allows leads to the host, or the relay could not be reached.
    Relay,
}

impl Reason {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Reason::Left => "left",
            Reason::Kicked => "kicked",
            Reason::RoomEnded => "room-ended",
            Reason::Refused(_) => "refused",
            Reason::InviteExpired => "invite-expired",
            Reason::InviteUsedUp => "invite-used-up",
            Reason::InviteUnknown => "invite-unknown",
            Reason::NotAdmitted => "not-admitted",
            Reason::Lost => "lost",
            Reason::Relay => "relay",
        }
    }

    pub(crate) fn refused(detail: impl Into<String>) -> Reason {
        Reason::Refused(detail.into())
    }

    /// What the host's `Rejected` to a join says.
    fn of_reject(r: &Reject) -> Reason {
        match r {
            Reject::InviteExpired => Reason::InviteExpired,
            Reject::InviteUsedUp => Reason::InviteUsedUp,
            Reject::NotAdmitted => Reason::NotAdmitted,
            other => Reason::refused(other.to_string()),
        }
    }
}

/// How one dial of a host failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DialError {
    Rejected(Reject),
    /// The far end closed with this application code before its Welcome.
    Closed(u64),
    /// The far end refuses connections: it is a guest, not a host.
    Refused,
    OtherVersion,
    KnockUnanswered,
    /// No answer, a failed handshake, or an answer out of turn.
    Failed,
}

impl DialError {
    pub(crate) fn of_connection(e: &ConnectionError) -> DialError {
        match e {
            ConnectionError::ApplicationClosed(c) => DialError::Closed(c.error_code.into_inner()),
            ConnectionError::ConnectionClosed(c)
                if c.error_code == TransportErrorCode::CONNECTION_REFUSED =>
            {
                DialError::Refused
            }
            ConnectionError::ConnectionClosed(c)
                if c.error_code == TransportErrorCode::crypto(NO_ALPN) =>
            {
                DialError::OtherVersion
            }
            _ => DialError::Failed,
        }
    }

    /// What the first join's failure tells the person. A search only asks for [`Self::answer`].
    pub(crate) fn reason(&self) -> Reason {
        let code = |c: u32| u64::from(c);
        match self {
            DialError::Rejected(r) => Reason::of_reject(r),
            DialError::Closed(c) if *c == code(CLOSE_UNKNOWN_INVITE) => Reason::InviteUnknown,
            DialError::Closed(c) if *c == code(CLOSE_KICKED) => Reason::Kicked,
            DialError::Closed(c) if *c == code(CLOSE_ROOM_ENDED) => Reason::RoomEnded,
            DialError::Closed(c) if *c == code(CLOSE_REPLACED) => {
                Reason::refused("Another join from this device took over.")
            }
            DialError::Closed(c) if *c == code(CLOSE_MOVED) => {
                Reason::refused("The host changed. Ask for a new link.")
            }
            DialError::Closed(c) if *c == code(CLOSE_PROTOCOL) => Reason::refused(CLOSED),
            DialError::Refused => {
                Reason::refused("That device is not hosting a room now. Ask for a new link.")
            }
            DialError::OtherVersion => {
                Reason::refused("The host runs another version of AudioMosh.")
            }
            DialError::KnockUnanswered => Reason::refused("The host did not answer. Try again."),
            DialError::Closed(_) | DialError::Failed => Reason::Lost,
        }
    }

    /// What a failed dial in a search came to.
    pub(crate) fn answer(&self) -> Answer {
        match self {
            DialError::Refused => Answer::Refused,
            DialError::Rejected(Reject::NotHosting) => Answer::NotHosting,
            _ => Answer::Failed,
        }
    }
}

/// What the loss of the host's connection means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Loss {
    Over(Reason),
    /// The host handed the room to this member.
    Moved(MemberIdx),
    /// The host is gone: search for the room.
    Lost,
}

/// What a failed connection means to member `me`, which last trusted `trusted`, from why it
/// closed. A close that names a new host other than `me` is a hand-off. A host that ended the
/// room, removed us or refused us says so with its code. Anything else, a timeout above all,
/// means the host is gone.
pub(crate) fn loss(close: Option<&ConnectionError>, trusted: &RoomState, me: MemberIdx) -> Loss {
    let Some(ConnectionError::ApplicationClosed(c)) = close else {
        return Loss::Lost;
    };
    let code = c.error_code.into_inner();
    let is = |known: u32| code == u64::from(known);
    if is(CLOSE_MOVED)
        && let [to] = c.reason[..]
    {
        let to = MemberIdx(to);
        if to != me && to != trusted.host && trusted.members.contains_key(&to) {
            return Loss::Moved(to);
        }
    }
    if is(CLOSE_UNKNOWN_INVITE) {
        Loss::Over(Reason::InviteUnknown)
    } else if is(CLOSE_KICKED) {
        Loss::Over(Reason::Kicked)
    } else if is(CLOSE_ROOM_ENDED) {
        Loss::Over(Reason::RoomEnded)
    } else if is(CLOSE_REPLACED) {
        Loss::Over(Reason::refused("Another join from this device took over."))
    } else if is(CLOSE_PROTOCOL) {
        Loss::Over(Reason::refused(CLOSED))
    } else {
        Loss::Lost
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::endpoint::{ApplicationClose, VarInt};
    use mosh_core::ids::{PeerAddr, PeerId};
    use mosh_core::room::join;

    fn closed(code: u32, reason: &'static [u8]) -> ConnectionError {
        ConnectionError::ApplicationClosed(ApplicationClose {
            error_code: VarInt::from_u32(code),
            reason: reason.into(),
        })
    }

    /// Member 0 hosts, members 1 and 2 are guests.
    fn room() -> RoomState {
        let mut s = RoomState::default();
        for i in 0..3 {
            join(
                &mut s,
                PeerId([i; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        s
    }

    #[test]
    fn each_close_code_ends_or_searches_as_the_app_guest_does() {
        let s = room();
        let of = |code, reason| loss(Some(&closed(code, reason)), &s, MemberIdx(2));
        assert_eq!(
            of(CLOSE_UNKNOWN_INVITE, b""),
            Loss::Over(Reason::InviteUnknown)
        );
        assert_eq!(of(CLOSE_KICKED, b"kicked"), Loss::Over(Reason::Kicked));
        assert_eq!(of(CLOSE_ROOM_ENDED, b""), Loss::Over(Reason::RoomEnded));
        for code in [CLOSE_PROTOCOL, CLOSE_REPLACED] {
            let Loss::Over(Reason::Refused(_)) = of(code, b"") else {
                panic!("code {code}");
            };
        }
        assert_eq!(of(0, b"silent"), Loss::Lost);
        assert_eq!(
            loss(Some(&ConnectionError::TimedOut), &s, MemberIdx(2)),
            Loss::Lost
        );
        assert_eq!(loss(None, &s, MemberIdx(2)), Loss::Lost);
    }

    #[test]
    fn a_moved_close_follows_only_another_member_of_the_trusted_state() {
        let s = room();
        let moved = |reason| loss(Some(&closed(CLOSE_MOVED, reason)), &s, MemberIdx(2));
        assert_eq!(moved(&[1]), Loss::Moved(MemberIdx(1)));
        assert_eq!(moved(&[2]), Loss::Lost, "the page cannot host");
        assert_eq!(moved(&[0]), Loss::Lost, "already the host");
        assert_eq!(moved(&[9]), Loss::Lost, "no such member");
        assert_eq!(moved(b""), Loss::Lost, "a host that stepped down");
    }

    #[test]
    fn each_refusal_of_a_join_has_its_reason() {
        let name = |r: Reject| DialError::Rejected(r).reason().name();
        assert_eq!(name(Reject::InviteExpired), "invite-expired");
        assert_eq!(name(Reject::InviteUsedUp), "invite-used-up");
        assert_eq!(name(Reject::NotAdmitted), "not-admitted");
        for r in [
            Reject::InviteRevoked,
            Reject::RoomFull,
            Reject::BadName,
            Reject::NameTaken,
            Reject::KnockTimeout,
            Reject::TooManyKnocks,
        ] {
            let text = r.to_string();
            assert_eq!(DialError::Rejected(r).reason(), Reason::Refused(text));
        }
        let unknown = DialError::of_connection(&closed(CLOSE_UNKNOWN_INVITE, b""));
        assert_eq!(unknown.reason(), Reason::InviteUnknown);
        assert_eq!(DialError::Failed.reason(), Reason::Lost);
    }

    #[test]
    fn only_a_refusing_guest_and_a_searcher_say_more_than_failed_to_a_search() {
        assert_eq!(DialError::Refused.answer(), Answer::Refused);
        assert_eq!(
            DialError::Rejected(Reject::NotHosting).answer(),
            Answer::NotHosting
        );
        assert_eq!(
            DialError::Rejected(Reject::RoomFull).answer(),
            Answer::Failed
        );
        assert_eq!(DialError::Closed(1).answer(), Answer::Failed);
    }
}
