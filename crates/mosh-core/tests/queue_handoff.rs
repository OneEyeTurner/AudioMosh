//! The stage hand-off of a live share through a Queue-mode cycle, driven by the room reducer: the
//! share's player pauses once when the queue takes the stage and plays again when the share gets
//! it back, with no pause or resume in the gaps between tracks.

use mosh_core::handoff::{Action, Handoff, Outcome, Policy, Stage, Step, Support};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::room::{Intent, ModeKind, RoomState, SourceInfo, SourceKind, apply, join};

const SHARER: MemberIdx = MemberIdx(1);
const SHARE: StreamKey = StreamKey {
    member: SHARER,
    source: SourceId(0),
};

/// Members 0 (the host), 1 and 2 in Queue mode, member 1 sharing a live app.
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
    go(&mut s, 1, publish(SourceId(0)));
    go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
    s
}

fn go(s: &mut RoomState, who: u8, intent: Intent) {
    apply(s, MemberIdx(who), intent, 0).unwrap();
}

fn publish(id: SourceId) -> Intent {
    let label = if id == SourceId::QUEUE {
        "song"
    } else {
        "Cider"
    };
    Intent::Publish(
        id,
        SourceInfo {
            label: label.into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        },
    )
}

fn enqueue(who: u8) -> Intent {
    Intent::Enqueue {
        title: format!("from m{who}"),
        duration_ms: None,
    }
}

type Event = (u64, Box<dyn Fn(&mut RoomState)>);

/// Runs `events` on the room every 50 ms of a 20 s clock, feeds the share's view of each stage to
/// its hand-off, and runs every action it asks for on a platform where each one works. Returns the
/// actions with their times, and every stage the room held, in order.
fn run(events: Vec<Event>) -> (Vec<(u64, Action)>, Vec<Option<StreamKey>>) {
    run_with(events, |_| Outcome::Done)
}

/// `run`, with the platform answering each action through `platform`.
fn run_with(
    events: Vec<Event>,
    platform: fn(Action) -> Outcome,
) -> (Vec<(u64, Action)>, Vec<Option<StreamKey>>) {
    let mut s = room();
    let support = Support {
        pause: true,
        mute: true,
    };
    let mut h = Handoff::new(Policy::Pause, support, 0);
    let (mut acts, mut stages) = (Vec::new(), vec![s.first_seat()]);
    let mut events = events.into_iter().peekable();
    for now in (0..20_000).step_by(50) {
        while let Some((_, f)) = events.next_if(|(at, _)| *at <= now) {
            f(&mut s);
            if stages.last() != Some(&s.first_seat()) {
                stages.push(s.first_seat());
            }
        }
        h.stage(Stage::of(&s.stage, SHARE), now);
        while let Step::Act(a) = h.next(now) {
            if a != Action::Check {
                acts.push((now, a));
            }
            h.outcome(platform(a), now);
        }
    }
    (acts, stages)
}

fn at(ms: u64, f: impl Fn(&mut RoomState) + 'static) -> Event {
    (ms, Box::new(f))
}

#[test]
fn the_share_pauses_for_the_queue_and_plays_when_the_last_track_ends() {
    let queue = |m: u8| StreamKey {
        member: MemberIdx(m),
        source: SourceId::QUEUE,
    };
    let (acts, stages) = run(vec![
        at(1_000, |s| go(s, 0, enqueue(0))),
        at(1_100, |s| go(s, 0, publish(SourceId::QUEUE))),
        at(1_200, |s| go(s, 2, enqueue(2))),
        // Track 0 ends; member 2 publishes its queue source 400 ms later.
        at(5_000, |s| {
            go(
                s,
                0,
                Intent::TrackEnded {
                    id: s.queue[0].id,
                    play: s.queue[0].played,
                },
            )
        }),
        at(5_050, |s| go(s, 0, Intent::Unpublish(SourceId::QUEUE))),
        at(5_400, |s| go(s, 2, publish(SourceId::QUEUE))),
        at(9_000, |s| {
            go(
                s,
                2,
                Intent::TrackEnded {
                    id: s.queue[0].id,
                    play: s.queue[0].played,
                },
            )
        }),
        at(9_100, |s| go(s, 2, Intent::Unpublish(SourceId::QUEUE))),
    ]);
    assert_eq!(
        stages,
        [
            Some(SHARE),
            Some(queue(0)),
            None,
            Some(queue(2)),
            Some(SHARE)
        ],
        "the share keeps the stage until the first track publishes, and gets it back at the end"
    );
    assert_eq!(
        acts,
        [(2_100, Action::Pause), (9_250, Action::Resume)],
        "one pause 1 s after the queue took the stage, one resume 250 ms after it came back"
    );
}

#[test]
fn a_song_queued_and_skipped_at_once_never_touches_the_player() {
    let (acts, stages) = run(vec![
        at(1_000, |s| go(s, 0, enqueue(0))),
        at(1_100, |s| go(s, 0, publish(SourceId::QUEUE))),
        at(1_500, |s| go(s, 2, Intent::Skip(s.queue[0].id))),
    ]);
    assert_eq!(stages.first(), Some(&Some(SHARE)));
    assert_eq!(stages.last(), Some(&Some(SHARE)));
    assert_eq!(acts, [], "the queue held the stage for less than a second");
}

#[test]
fn a_player_the_user_paused_plays_when_the_share_gets_the_stage_back() {
    // The user paused the player before the queue took the stage, so the pause finds nothing to
    // pause and holds nothing. The share's return after the last track is a pick, so it plays.
    let (acts, _) = run_with(
        vec![
            at(1_000, |s| go(s, 0, enqueue(0))),
            at(1_100, |s| go(s, 0, publish(SourceId::QUEUE))),
            at(5_000, |s| {
                go(
                    s,
                    0,
                    Intent::TrackEnded {
                        id: s.queue[0].id,
                        play: s.queue[0].played,
                    },
                )
            }),
        ],
        |a| match a {
            Action::Pause => Outcome::Nothing,
            _ => Outcome::Done,
        },
    );
    assert_eq!(
        acts,
        [(2_100, Action::Pause), (6_000, Action::Play)],
        "a pick plays the player 1 s after the share is back"
    );
}
