use iroh::endpoint::{ConnectionError, TransportErrorCode};
use mosh_core::ids::MemberIdx;
use mosh_core::invite::InviteToken;
use mosh_core::migrate::Answer;
use mosh_core::room::{Reject, RoomState};
use mosh_core::wire::{
    CLOSE_KICKED, CLOSE_MOVED, CLOSE_PROTOCOL, CLOSE_REPLACED, CLOSE_ROOM_ENDED,
    CLOSE_UNKNOWN_INVITE, NO_ALPN, ON_KEY,
};

const CLOSED: &str = "The host closed the connection.";
const REPLACED: &str = "Another join from this device took over.";
const NO_WALK_IN: &str = "This room is not letting friends walk in.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reason {
    Left,
    Kicked,
    RoomEnded,
    /// Any refusal without a reason of its own. `again`: the same invite may work on another try.
    Refused {
        sentence: String,
        again: bool,
    },
    InviteExpired,
    InviteUsedUp,
    InviteUnknown,
    NotAdmitted,
    Lost,
    Relay {
        again: bool,
    },
}

impl Reason {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Reason::Left => "left",
            Reason::Kicked => "kicked",
            Reason::RoomEnded => "room-ended",
            Reason::Refused { .. } => "refused",
            Reason::InviteExpired => "invite-expired",
            Reason::InviteUsedUp => "invite-used-up",
            Reason::InviteUnknown => "invite-unknown",
            Reason::NotAdmitted => "not-admitted",
            Reason::Lost => "lost",
            Reason::Relay { .. } => "relay",
        }
    }

    /// Whether the same invite may work on another try, at once or under another name.
    pub(crate) fn again(&self) -> bool {
        match self {
            Reason::Left | Reason::NotAdmitted | Reason::Lost => true,
            Reason::Refused { again, .. } | Reason::Relay { again } => *again,
            Reason::Kicked
            | Reason::RoomEnded
            | Reason::InviteExpired
            | Reason::InviteUsedUp
            | Reason::InviteUnknown => false,
        }
    }

    /// `words` may lack a capital and a full stop, as `Reject`'s do.
    pub(crate) fn refused(words: impl Into<String>, again: bool) -> Reason {
        let words = words.into();
        let mut chars = words.chars();
        let mut sentence: String = chars
            .next()
            .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect());
        if !sentence.ends_with('.') {
            sentence.push('.');
        }
        Reason::Refused { sentence, again }
    }

    fn of_reject(r: &Reject) -> Reason {
        match r {
            Reject::InviteExpired => Reason::InviteExpired,
            Reject::InviteUsedUp => Reason::InviteUsedUp,
            Reject::NotAdmitted => Reason::NotAdmitted,
            other => Reason::refused(
                other.to_string(),
                matches!(
                    other,
                    Reject::RoomFull
                        | Reject::BadName
                        | Reject::NameTaken
                        | Reject::KnockTimeout
                        | Reject::TooManyKnocks
                ),
            ),
        }
    }
}

/// The way into a room that a join takes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Door {
    /// The invite of a link.
    Link(InviteToken),
    /// The host's device key alone, as a friend with no link dials it. Its refusals name no link.
    Key,
}

impl Door {
    pub(crate) fn invite(self) -> InviteToken {
        match self {
            Door::Link(invite) => invite,
            Door::Key => ON_KEY,
        }
    }

    /// Why a dial through this door failed, in the page's words.
    pub(crate) fn reason(self, error: &DialError) -> Reason {
        if let Door::Link(_) = self {
            return error.reason();
        }
        let sentence = match error {
            // A host that will not take the page closes as for an invite it does not know.
            DialError::Closed(c) if *c == u64::from(CLOSE_UNKNOWN_INVITE) => NO_WALK_IN,
            DialError::Closed(c) if *c == u64::from(CLOSE_MOVED) => "The host changed. Look again.",
            DialError::Refused => "That friend is not hosting a room now.",
            DialError::OtherVersion => {
                "The host needs a newer version of AudioMosh. Ask your friend to update it."
            }
            DialError::Failed => "Your friend's room could not be reached. Look again.",
            other => return other.reason(),
        };
        Reason::refused(sentence, false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DialError {
    Rejected(Reject),
    Closed(u64),
    Refused,
    OtherVersion,
    KnockUnanswered,
    /// The host answered, with what a join cannot take.
    OutOfTurn,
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

    pub(crate) fn reason(&self) -> Reason {
        let code = |c: u32| u64::from(c);
        match self {
            DialError::Rejected(r) => Reason::of_reject(r),
            DialError::Closed(c) if *c == code(CLOSE_UNKNOWN_INVITE) => Reason::InviteUnknown,
            DialError::Closed(c) if *c == code(CLOSE_KICKED) => Reason::Kicked,
            DialError::Closed(c) if *c == code(CLOSE_ROOM_ENDED) => Reason::RoomEnded,
            DialError::Closed(c) if *c == code(CLOSE_REPLACED) => Reason::refused(REPLACED, true),
            DialError::Closed(c) if *c == code(CLOSE_MOVED) => {
                Reason::refused("The host changed. Ask for a new link.", false)
            }
            DialError::Closed(c) if *c == code(CLOSE_PROTOCOL) => Reason::refused(CLOSED, true),
            DialError::Refused => Reason::refused(
                "That device is not hosting a room now. Ask for a new link.",
                false,
            ),
            DialError::OtherVersion => Reason::refused(
                "The host needs a newer version of AudioMosh. Ask your friend to update it and \
                 send a new link.",
                false,
            ),
            DialError::KnockUnanswered => {
                Reason::refused("The host did not answer. Try again.", true)
            }
            DialError::Closed(_) | DialError::OutOfTurn | DialError::Failed => Reason::Lost,
        }
    }

    pub(crate) fn answer(&self) -> Answer {
        match self {
            DialError::Refused => Answer::Refused,
            DialError::Rejected(Reject::NotHosting) => Answer::NotHosting,
            _ => Answer::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Loss {
    Over(Reason),
    Moved(MemberIdx),
    Lost,
}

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
        // Only a host before `/31` hands the page the room, when no app member is left to take it.
        if to == me {
            return Loss::Over(Reason::RoomEnded);
        }
        if to != trusted.host && trusted.members.contains_key(&to) {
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
        Loss::Over(Reason::refused(REPLACED, true))
    } else if is(CLOSE_PROTOCOL) {
        Loss::Over(Reason::refused(CLOSED, true))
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
            let Loss::Over(Reason::Refused { again: true, .. }) = of(code, b"") else {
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
        assert_eq!(
            moved(&[2]),
            Loss::Over(Reason::RoomEnded),
            "handed to the page, which cannot host"
        );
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
        let said = |r: Reject| match DialError::Rejected(r).reason() {
            Reason::Refused { sentence, again } => (sentence, again),
            other => panic!("{other:?}"),
        };
        assert_eq!(said(Reject::RoomFull), ("Room is full.".into(), true));
        assert_eq!(
            said(Reject::InviteRevoked),
            (
                "The host turned this invite off. Ask for a new link.".into(),
                false
            )
        );
        for r in [
            Reject::BadName,
            Reject::NameTaken,
            Reject::KnockTimeout,
            Reject::TooManyKnocks,
        ] {
            assert!(said(r).1);
        }
        let unknown = DialError::of_connection(&closed(CLOSE_UNKNOWN_INVITE, b""));
        assert_eq!(unknown.reason(), Reason::InviteUnknown);
        assert_eq!(DialError::Failed.reason(), Reason::Lost);
    }

    #[test]
    fn a_join_on_a_key_says_no_word_of_a_link() {
        let closed = |code: u32| DialError::Closed(u64::from(code));
        let said = |e: &DialError| match Door::Key.reason(e) {
            Reason::Refused { sentence, again } => (sentence, again),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            said(&closed(CLOSE_UNKNOWN_INVITE)),
            (NO_WALK_IN.into(), false)
        );
        for e in [
            closed(CLOSE_MOVED),
            DialError::Refused,
            DialError::OtherVersion,
            DialError::Failed,
        ] {
            let (sentence, again) = said(&e);
            assert!(!sentence.contains("link") && !again, "{e:?}: {sentence}");
        }
        // The rest read as they do through a link, and a link's refusals are unchanged.
        let full = DialError::Rejected(Reject::RoomFull);
        assert_eq!(Door::Key.reason(&full), full.reason());
        let link = Door::Link(ON_KEY);
        assert_eq!(
            link.reason(&closed(CLOSE_UNKNOWN_INVITE)),
            Reason::InviteUnknown
        );
        assert_eq!(Door::Key.invite(), ON_KEY);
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
