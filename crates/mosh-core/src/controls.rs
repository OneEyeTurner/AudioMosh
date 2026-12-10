//! What the stage offers the member looking at it, derived from the room state alone.
//!
//! The stage bar draws only the controls a [`StageControls`] allows. Each flag is either an intent
//! the host accepts from this member right now, or a local setting that changes what this member
//! hears. Live audio plays as it is captured, so nothing can retime it. A queued track is decoded
//! from a file on its owner's machine, so later speed, pitch and effects controls belong to queued
//! tracks only: they add a flag here and a control in the bar. A live share's own player can skip
//! and pause, so Next, Previous and Play/Pause go to live shares only (see `remote`).

use crate::ids::{MemberIdx, SourceId, StreamKey};
use crate::remote::{MediaAction, may_press};
use crate::room::{Mode, RoomState};
use crate::wire::Version;

/// What kind of stream is on stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageKind {
    /// A member's live share: apps, the system mix or a device. It plays in real time only.
    Live,
    /// A member's queued track, decoded from a file on the owner's machine.
    Queued,
}

/// Who is looking at the stage, relative to it. The owner of the stage stream counts as its
/// owner even when it is the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner,
    Host,
    Guest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageControls {
    pub key: StreamKey,
    pub kind: StageKind,
    pub role: Role,
    /// The queue entry that plays on this seat ([`RoomState::playing_track`]), while the seat is
    /// its owner's queue source. That is the head in Queue mode, and in Open and Multi the first
    /// track of the member whose queue holds the seat.
    pub entry: Option<u32>,
    /// The host accepts `Intent::Skip(entry)` from this member, and it ends the entry on stage.
    pub skip: bool,
    /// This member hears the stream when it listens to the stage, so a local volume changes
    /// what it hears. A member never hears its own live share.
    pub volume: bool,
    /// The host accepts `Intent::SetRepeat` for the entry on stage from this member: its owner
    /// or the host, so Loop works on it.
    pub repeat: bool,
    /// The host accepts `Intent::SetEffects` for the entry on stage from this member: any member,
    /// as with `skip`. An older host lets only the owner and the host (see
    /// [`StageControls::under`]).
    pub effects: bool,
    /// This member can move the entry on stage to another point: it is the owner, whose machine
    /// decodes the file (`Session::seek_queue`). No intent goes to the host, which only shows
    /// the progress that follows.
    pub seek: bool,
    /// The host forwards this member's press of Next, Previous or Play/Pause to the sharer
    /// (`remote::may_press`): a live share whose player can do it, pressed by the sharer, the
    /// host, or a guest the sharer lets in.
    pub next: bool,
    pub previous: bool,
    pub play_pause: bool,
    /// The host accepts `Intent::LeaveStage` for this seat from this member: in Multi, the seat's
    /// member or the host. The same members may set the seat's level (`Intent::SetSeatLevel`).
    pub leave: bool,
}

impl StageControls {
    /// These controls as a host that speaks `host` enforces them. Below `/30` (0.4.0 speaks
    /// `/20`) only the owner and the host set effects.
    // shortcut: a `/30` host built before the rule changed looks the same on the wire. It refuses
    // a guest with `Reject::NotYours`, which the app shows as a toast. Take a new ALPN number for
    // the rule if such hosts stay in use.
    pub fn under(mut self, host: Version) -> Self {
        if host < Version::V30 && self.role == Role::Guest {
            self.effects = false;
        }
        self
    }
}

/// The controls `me` may use on each seat, in seat order. A seat whose stream is not published
/// yet (a queue its owner has not started) offers nothing, so it is left out. Empty when nothing
/// is on stage or `me` is not in the room.
pub fn stage_controls(state: &RoomState, me: MemberIdx) -> Vec<StageControls> {
    if !state.members.contains_key(&me) {
        return Vec::new();
    }
    state
        .stage
        .iter()
        .filter(|seat| state.is_published(seat.key))
        .map(|seat| seat_controls(state, me, seat.key))
        .collect()
}

fn seat_controls(state: &RoomState, me: MemberIdx, key: StreamKey) -> StageControls {
    // By source, not by the kind a member claims: only the queue task sends on the queue source.
    let kind = if key.source == SourceId::QUEUE {
        StageKind::Queued
    } else {
        StageKind::Live
    };
    let role = if key.member == me {
        Role::Owner
    } else if me == state.host {
        Role::Host
    } else {
        Role::Guest
    };
    let entry = state
        .playing_track(key.member)
        .filter(|_| kind == StageKind::Queued)
        .map(|e| e.id);
    StageControls {
        key,
        kind,
        role,
        entry,
        skip: entry.is_some(),
        volume: key.audible_to(me),
        repeat: entry.is_some() && (role == Role::Owner || me == state.host),
        effects: entry.is_some(),
        seek: entry.is_some() && role == Role::Owner,
        next: may_press(state, me, key, MediaAction::Next).is_ok(),
        previous: may_press(state, me, key, MediaAction::Previous).is_ok(),
        play_pause: may_press(state, me, key, MediaAction::PlayPause).is_ok(),
        leave: state.mode == Mode::Multi && (role == Role::Owner || me == state.host),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{PeerAddr, PeerId};
    use crate::remote::{Can, Desk, Remote};
    use crate::room::{
        Effects, Intent, ModeKind, Repeat, SourceInfo, SourceKind, apply, away, join, leave, tick,
    };
    use proptest::prelude::*;

    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }

    fn go(s: &mut RoomState, who: u8, intent: Intent) {
        apply(s, MemberIdx(who), intent, 0).unwrap();
    }

    fn publish(s: &mut RoomState, who: u8, src: u8, kind: SourceKind) {
        let info = SourceInfo {
            label: "x".into(),
            kind,
            remote: Default::default(),
        };
        go(s, who, Intent::Publish(SourceId(src), info));
    }

    fn enqueue(s: &mut RoomState, who: u8) {
        let title = "song".into();
        go(
            s,
            who,
            Intent::Enqueue {
                title,
                duration_ms: Some(1000),
            },
        );
    }

    /// Members 0 (the host), 1 and 2.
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

    fn controls(s: &RoomState, me: u8) -> StageControls {
        stage_controls(s, MemberIdx(me))
            .into_iter()
            .next()
            .expect("something is on stage")
    }

    #[test]
    fn nothing_on_stage_offers_nothing() {
        assert!(stage_controls(&room(), MemberIdx(1)).is_empty());
    }

    #[test]
    fn a_live_share_is_live_and_only_others_get_a_volume() {
        let mut s = room();
        publish(&mut s, 1, 0, SourceKind::Apps);
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "Open mode stages the first share"
        );
        let theirs = controls(&s, 2);
        assert_eq!(
            theirs,
            StageControls {
                key: key(1, 0),
                kind: StageKind::Live,
                role: Role::Guest,
                entry: None,
                skip: false,
                volume: true,
                repeat: false,
                effects: false,
                seek: false,
                next: false,
                previous: false,
                play_pause: false,
                leave: false,
            }
        );
        let mine = controls(&s, 1);
        assert_eq!((mine.role, mine.volume), (Role::Owner, false));
        assert_eq!(controls(&s, 0).role, Role::Host);
    }

    #[test]
    fn media_keys_follow_the_player_and_the_sharers_consent() {
        let mut s = room();
        let can = Can {
            next: true,
            previous: false,
            play_pause: true,
        };
        let publish_with = |s: &mut RoomState, guests: bool| {
            let info = SourceInfo {
                label: "Spotify".into(),
                kind: SourceKind::Apps,
                remote: Remote { can, guests },
            };
            go(s, 1, Intent::Publish(SourceId(0), info));
        };
        publish_with(&mut s, false);
        let keys = |c: StageControls| (c.next, c.previous, c.play_pause);
        assert_eq!(
            keys(controls(&s, 0)),
            (true, false, true),
            "the host always"
        );
        assert_eq!(
            keys(controls(&s, 1)),
            (true, false, true),
            "the sharer always"
        );
        assert_eq!(
            keys(controls(&s, 2)),
            (false, false, false),
            "a guest not yet"
        );
        publish_with(&mut s, true);
        assert_eq!(keys(controls(&s, 2)), (true, false, true), "a guest let in");
        // A queued track has no player to press.
        go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
        enqueue(&mut s, 1);
        let mut info = SourceInfo {
            label: "song".into(),
            kind: SourceKind::File,
            remote: Remote { can, guests: true },
        };
        go(&mut s, 1, Intent::Publish(SourceId::QUEUE, info.clone()));
        assert_eq!(keys(controls(&s, 2)), (false, false, false));
        info.kind = SourceKind::Apps;
        go(&mut s, 1, Intent::Publish(SourceId::QUEUE, info));
        assert_eq!(
            keys(controls(&s, 0)),
            (false, false, false),
            "whatever it claims"
        );
    }

    #[test]
    fn a_live_share_stays_live_whatever_kind_it_claims() {
        let mut s = room();
        publish(&mut s, 1, 3, SourceKind::File);
        assert_eq!(controls(&s, 2).kind, StageKind::Live);
    }

    #[test]
    fn a_queued_track_in_queue_mode_can_be_skipped_by_anyone() {
        let mut s = room();
        go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
        enqueue(&mut s, 1);
        publish(&mut s, 1, SourceId::QUEUE.0, SourceKind::File);
        let head = s.queue[0].id;
        for (me, role) in [(0, Role::Host), (1, Role::Owner), (2, Role::Guest)] {
            let c = controls(&s, me);
            assert_eq!(c.kind, StageKind::Queued, "member {me}");
            assert_eq!(c.role, role, "member {me}");
            assert_eq!(c.entry, Some(head), "member {me}");
            assert!(c.skip, "member {me}");
            assert!(
                c.volume,
                "member {me}: the owner hears its own queued track"
            );
            assert_eq!(
                c.repeat,
                me != 2,
                "member {me}: only the owner and the host loop it"
            );
            assert!(c.effects, "member {me}: anyone changes its effects");
            assert_eq!(c.seek, me == 1, "member {me}: only the owner moves it");
        }
    }

    #[test]
    fn a_queue_on_stage_in_open_mode_can_be_skipped_by_anyone() {
        let mut s = room();
        enqueue(&mut s, 1);
        go(&mut s, 1, Intent::TakeStage(key(1, SourceId::QUEUE.0)));
        assert!(
            stage_controls(&s, MemberIdx(2)).is_empty(),
            "nothing to control before the queue source is published"
        );
        publish(&mut s, 1, SourceId::QUEUE.0, SourceKind::File);
        let head = Some(s.queue[0].id);
        let c = controls(&s, 2);
        assert_eq!((c.entry, c.skip, c.repeat), (head, true, false));
        let c = controls(&s, 0);
        assert_eq!(
            (c.entry, c.skip, c.repeat),
            (head, true, true),
            "the host sets repeats"
        );
    }

    #[test]
    fn a_queue_that_wins_the_vote_has_the_controls_it_has_in_open() {
        let mut s = room();
        enqueue(&mut s, 1);
        go(&mut s, 0, Intent::SetMode(ModeKind::Elected));
        go(&mut s, 2, Intent::Vote(Some(key(1, SourceId::QUEUE.0))));
        publish(&mut s, 1, SourceId::QUEUE.0, SourceKind::File);
        let head = Some(s.queue[0].id);
        let c = controls(&s, 2);
        assert_eq!(
            (c.kind, c.entry, c.skip, c.repeat),
            (StageKind::Queued, head, true, false)
        );
    }

    #[test]
    fn under_an_older_host_a_guest_gets_no_effects() {
        let mut s = room();
        go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
        enqueue(&mut s, 1);
        publish(&mut s, 1, SourceId::QUEUE.0, SourceKind::File);
        for host in [Version::V20, Version::V29] {
            for me in 0..3 {
                let c = controls(&s, me);
                assert_eq!(
                    c.clone().under(host).effects,
                    me != 2,
                    "{host:?} member {me}"
                );
            }
        }
        for me in 0..3 {
            let c = controls(&s, me);
            assert_eq!(c.clone().under(Version::V30), c, "member {me}");
        }
    }

    #[test]
    fn a_member_outside_the_room_sees_no_controls() {
        let mut s = room();
        publish(&mut s, 1, 0, SourceKind::Apps);
        leave(&mut s, MemberIdx(2));
        assert!(stage_controls(&s, MemberIdx(2)).is_empty());
    }

    #[test]
    fn in_multi_every_seat_has_controls_and_leave_is_for_its_member_and_the_host() {
        let mut s = room();
        publish(&mut s, 1, 0, SourceKind::Apps);
        publish(&mut s, 2, 0, SourceKind::Apps);
        enqueue(&mut s, 0);
        go(&mut s, 0, Intent::SetMode(ModeKind::Multi));
        assert_eq!(s.stage.len(), 1, "Open's stage is the first seat");
        go(&mut s, 2, Intent::TakeStage(key(2, 0)));
        go(&mut s, 0, Intent::TakeStage(key(0, SourceId::QUEUE.0)));
        publish(&mut s, 0, SourceId::QUEUE.0, SourceKind::File);
        let keys = |me| {
            stage_controls(&s, MemberIdx(me))
                .iter()
                .map(|c| c.key)
                .collect::<Vec<_>>()
        };
        let want = vec![key(1, 0), key(2, 0), key(0, SourceId::QUEUE.0)];
        for me in 0..3 {
            assert_eq!(keys(me), want, "member {me} sees a bar per seat");
        }
        let leave = |me: u8| {
            stage_controls(&s, MemberIdx(me))
                .iter()
                .map(|c| c.leave)
                .collect::<Vec<_>>()
        };
        assert_eq!(leave(0), [true, true, true], "the host takes any seat off");
        assert_eq!(leave(1), [true, false, false]);
        assert_eq!(leave(2), [false, true, false]);
        let queued = stage_controls(&s, MemberIdx(1))[2].clone();
        assert_eq!(
            (queued.kind, queued.entry),
            (StageKind::Queued, Some(s.queue[0].id))
        );
        assert!(
            queued.skip && !queued.repeat && !queued.seek,
            "a guest on a queued seat"
        );
        go(&mut s, 0, Intent::SetMode(ModeKind::Open));
        let leave: Vec<bool> = stage_controls(&s, MemberIdx(0))
            .iter()
            .map(|c| c.leave)
            .collect();
        assert_eq!(leave, [false], "no one leaves outside Multi");
    }

    #[derive(Debug, Clone)]
    enum Op {
        Join(u8),
        Leave(u8),
        Away(u8),
        Apply(u8, Intent),
        Tick,
    }

    fn arb_op() -> impl Strategy<Value = (u64, Op)> {
        let src = prop_oneof![0u8..2, Just(255u8)].prop_map(SourceId);
        let kind = prop_oneof![Just(SourceKind::Apps), Just(SourceKind::File)];
        let remote = any::<[bool; 4]>().prop_map(|[next, previous, play_pause, guests]| Remote {
            can: Can {
                next,
                previous,
                play_pause,
            },
            guests,
        });
        let intent = prop_oneof![
            (src.clone(), kind, remote).prop_map(|(i, kind, remote)| Intent::Publish(
                i,
                SourceInfo {
                    label: "x".into(),
                    kind,
                    remote,
                }
            )),
            src.clone().prop_map(Intent::Unpublish),
            prop_oneof![
                Just(ModeKind::Open),
                Just(ModeKind::Elected),
                Just(ModeKind::Queue),
                Just(ModeKind::Multi),
                Just(ModeKind::RoundRobin { turn_ms: 10_000 }),
            ]
            .prop_map(Intent::SetMode),
            (0u8..4, src.clone()).prop_map(|(m, s)| Intent::TakeStage(StreamKey {
                member: MemberIdx(m),
                source: s
            })),
            Just(Intent::Enqueue {
                title: "t".into(),
                duration_ms: None
            }),
            (0u32..6).prop_map(Intent::RemoveQueued),
            (0u32..6).prop_map(Intent::Skip),
            (0u32..6, 0u32..6).prop_map(|(id, to)| Intent::MoveQueued { id, to }),
            (0u32..6, 0u32..2).prop_map(|(id, play)| Intent::TrackEnded { id, play }),
            (0u32..6, prop_oneof![Just(Repeat::Off), Just(Repeat::Loop)])
                .prop_map(|(id, repeat)| Intent::SetRepeat { id, repeat }),
            (0u8..4, src).prop_map(|(m, s)| Intent::LeaveStage(StreamKey {
                member: MemberIdx(m),
                source: s
            })),
        ];
        let op = prop_oneof![
            (0u8..6).prop_map(Op::Join),
            (1u8..4).prop_map(Op::Leave),
            (1u8..4).prop_map(Op::Away),
            (0u8..4, intent).prop_map(|(m, i)| Op::Apply(m, i)),
            Just(Op::Tick),
        ];
        (0u64..12_000, op)
    }

    proptest! {
        /// With a stream on stage, the bar offers Skip exactly when the host would take it, and
        /// that Skip ends the entry on stage and nothing else. It offers a volume exactly when
        /// the member hears the stream.
        #[test]
        fn controls_match_what_the_room_accepts(ops in proptest::collection::vec(arb_op(), 1..80)) {
            let mut s = RoomState::default();
            let mut now = 0;
            for (dt, op) in ops {
                now += dt;
                match op {
                    Op::Join(p) => { let _ = join(&mut s, PeerId([p; 32]), format!("m{p}").into(), PeerAddr::default()); }
                    Op::Leave(m) => leave(&mut s, MemberIdx(m)),
                    Op::Away(m) => away(&mut s, MemberIdx(m), now + 20_000),
                    Op::Apply(m, i) => { let _ = apply(&mut s, MemberIdx(m), i, now); }
                    Op::Tick => { tick(&mut s, now); }
                }
                for me in (0..4).map(MemberIdx) {
                    let all = stage_controls(&s, me);
                    let in_room = s.members.contains_key(&me);
                    let published: Vec<StreamKey> = s.stage.iter().map(|t| t.key).filter(|k| s.is_published(*k)).collect();
                    let keys: Vec<StreamKey> = all.iter().map(|c| c.key).collect();
                    prop_assert_eq!(keys, if in_room { published } else { Vec::new() });
                    for c in all {
                        prop_assert_eq!(c.volume, c.key.audible_to(me));
                        // With the current track on stage, the bar offers Skip exactly when a Skip of it
                        // from this member is accepted and ends it. A Skip naming a gone track is
                        // accepted too but changes nothing, so acceptance alone is not enough. A live
                        // share that keeps the stage until the head's owner publishes is not the
                        // current track, so the bar offers no Skip for it.
                        let head = s
                            .playing_tracks()
                            .find(|e| c.key == StreamKey { member: e.owner, source: SourceId::QUEUE })
                            .map(|e| e.id);
                        let mut after = s.clone();
                        let skipped = head.is_some_and(|h| {
                            apply(&mut after, me, Intent::Skip(h), now).is_ok()
                                && after.queue.iter().all(|e| e.id != h)
                        });
                        prop_assert_eq!(c.skip, skipped, "Skip offered and accepted differ");
                        if c.skip {
                            prop_assert_eq!(c.entry, head);
                            prop_assert!(after.queue.iter().all(|e| Some(e.id) != c.entry), "Skip left the entry");
                            prop_assert_eq!(after.queue.len() + 1, s.queue.len(), "Skip ended more than the entry");
                        }
                        // Loop is offered exactly when the host takes a SetRepeat of the entry on stage
                        // from this member.
                        let looped = c.entry.is_some_and(|h| {
                            let mut after = s.clone();
                            apply(&mut after, me, Intent::SetRepeat { id: h, repeat: Repeat::Loop }, now).is_ok()
                        });
                        prop_assert_eq!(c.repeat, looped, "Loop offered and accepted differ");
                        // Effects likewise, with a change the reducer takes as one.
                        let nightcore = Effects { speed: 125, ..Effects::NONE };
                        let shaped = c.entry.is_some_and(|h| {
                            let mut after = s.clone();
                            apply(&mut after, me, Intent::SetEffects { id: h, effects: nightcore }, now).is_ok()
                        });
                        prop_assert_eq!(c.effects, shaped, "effects offered and accepted differ");
                        // Seek is offered exactly to the member whose file plays on stage.
                        let owns = c.entry.is_some_and(|h| s.queue.iter().any(|e| e.id == h && e.owner == me));
                        prop_assert_eq!(c.seek, owns, "Seek offered to a member who does not own the track");
                        if c.kind == StageKind::Live {
                            prop_assert!(c.entry.is_none() && !c.skip && !c.repeat && !c.effects && !c.seek);
                        }
                        // The bar offers a media key exactly when the host's desk, with no press
                        // before, forwards it to the sharer.
                        for (offered, action) in [
                            (c.next, MediaAction::Next),
                            (c.previous, MediaAction::Previous),
                            (c.play_pause, MediaAction::PlayPause),
                        ] {
                            let forwarded = Desk::default().press(&s, me, c.key, action, now);
                            prop_assert_eq!(offered, forwarded.is_ok(), "{:?} offered and forwarded differ", action);
                            if let Ok(f) = forwarded {
                                prop_assert_eq!((f.to, f.source, f.from), (c.key.member, c.key.source, me));
                                prop_assert_eq!(c.kind, StageKind::Live, "a media key on a queued track");
                            }
                        }
                        let mut after = s.clone();
                        let left = apply(&mut after, me, Intent::LeaveStage(c.key), now).is_ok();
                        prop_assert_eq!(c.leave, left, "Leave offered and accepted differ");
                    }
                }
            }
        }
    }
}
