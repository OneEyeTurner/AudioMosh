use mosh_core::ids::{MemberIdx, StreamKey};
use mosh_core::room::RoomState;
use serde_json::{Value, json};

use crate::end::Reason;

/// A stream as one number, `member * 256 + source`, which `on_audio` and `stage` share.
pub(crate) fn stream_id(key: StreamKey) -> u32 {
    u32::from(key.member.0) << 8 | u32::from(key.source.0)
}

#[derive(Debug)]
pub(crate) enum Event<'a> {
    Knocking,
    Joined(MemberIdx),
    Room(&'a RoomState, MemberIdx),
    Searching,
    Ended(&'a Reason),
}

impl Event<'_> {
    pub(crate) fn to_json(&self) -> Value {
        match *self {
            Event::Knocking => json!({ "type": "knocking" }),
            Event::Joined(me) => json!({ "type": "joined", "me": me.0 }),
            Event::Room(state, me) => room(state, me),
            Event::Searching => json!({ "type": "searching" }),
            Event::Ended(reason) => {
                let mut event = json!({
                    "type": "ended",
                    "reason": reason.name(),
                    "again": reason.again(),
                });
                if let Reason::Refused { sentence, .. } = reason {
                    event["detail"] = json!(sentence);
                }
                event
            }
        }
    }
}

/// Every name came from a peer, so the page shows it as text only.
fn room(s: &RoomState, me: MemberIdx) -> Value {
    let members: Vec<Value> = s
        .members
        .iter()
        .map(|(idx, m)| {
            json!({
                "idx": idx.0,
                "name": m.name,
                "avatar": m.avatar,
                "listenOnly": m.listen_only,
                "away": m.is_away(),
                "verified": m.verified,
            })
        })
        .collect();
    let stage: Vec<Value> = s
        .stage
        .iter()
        .map(|seat| {
            let name = s.members.get(&seat.key.member).map(|m| m.name.as_str());
            json!({
                "key": stream_id(seat.key),
                "level": seat.level,
                "member": seat.key.member.0,
                "name": name.unwrap_or_default(),
            })
        })
        .collect();
    json!({
        "type": "room",
        "host": s.host.0,
        "me": me.0,
        "members": members,
        "stage": stage,
        "term": s.term,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::avatar::Avatar;
    use mosh_core::ids::{PeerAddr, PeerId, SourceId};
    use mosh_core::room::{Profile, Seat, join};

    #[test]
    fn a_room_event_carries_the_members_and_the_stage() {
        let mut s = RoomState::default();
        let ann = join(&mut s, PeerId([1; 32]), "ann".into(), PeerAddr::default()).unwrap();
        let page = Profile::listener("web", Avatar::default());
        let me = join(&mut s, PeerId([2; 32]), page, PeerAddr::default()).unwrap();
        s.members.get_mut(&me).unwrap().verified = true;
        s.stage = vec![Seat::new(StreamKey {
            member: ann,
            source: SourceId(3),
        })];
        s.term = 4;
        let avatar = json!({
            "head": "round", "eyes": "two", "look": "googly", "mouth": "smile",
            "top": "antennae", "extra": "plain", "skin": "lime", "backdrop": "night",
        });
        assert_eq!(
            Event::Room(&s, me).to_json(),
            json!({
                "type": "room",
                "host": 0,
                "me": 1,
                "term": 4,
                "members": [
                    { "idx": 0, "name": "ann", "avatar": avatar, "listenOnly": false, "away": false, "verified": false },
                    { "idx": 1, "name": "web", "avatar": avatar, "listenOnly": true, "away": false, "verified": true },
                ],
                "stage": [{ "key": 3, "level": 100, "member": 0, "name": "ann" }],
            })
        );
    }

    #[test]
    fn a_stream_is_member_times_256_plus_source() {
        let key = StreamKey {
            member: MemberIdx(2),
            source: SourceId::QUEUE,
        };
        assert_eq!(stream_id(key), 2 * 256 + 255);
    }

    #[test]
    fn only_a_refusal_carries_detail() {
        assert_eq!(
            Event::Ended(&Reason::Kicked).to_json(),
            json!({ "type": "ended", "reason": "kicked", "again": false })
        );
        assert_eq!(
            Event::Ended(&Reason::refused("room is full", true)).to_json(),
            json!({ "type": "ended", "reason": "refused", "again": true, "detail": "Room is full." })
        );
    }
}
