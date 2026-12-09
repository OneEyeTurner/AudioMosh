//! What the UI sees: the room state in camelCase, built in one place from [`RoomState`].
//!
//! Every string here came from a peer. The UI draws each one isolated.

use mosh_core::avatar::Avatar;
use mosh_core::controls::{Role, StageKind, stage_controls};
use mosh_core::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use mosh_core::remote::{MediaAction, MediaResult};
use mosh_core::room::{
    Effects, Mode, ModeKind, Reject, Repeat, RoomState, SourceKind, move_target,
};
use mosh_core::turns::{
    self, Block, Phase, Played, Preset, Roster, Sequence, Slot, TurnRule, Turns,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyView {
    pub member: u8,
    pub source: u8,
}

impl From<StreamKey> for KeyView {
    fn from(k: StreamKey) -> Self {
        Self {
            member: k.member.0,
            source: k.source.0,
        }
    }
}

impl From<KeyView> for StreamKey {
    fn from(k: KeyView) -> Self {
        Self {
            member: MemberIdx(k.member),
            source: SourceId(k.source),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum KindView {
    Apps,
    System,
    Device,
    File,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SourceView {
    pub id: u8,
    pub label: String,
    pub kind: KindView,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MemberView {
    pub idx: u8,
    pub name: String,
    /// The first 8 hex characters of the peer id.
    pub peer_short: String,
    pub sources: Vec<SourceView>,
    pub vote: Option<KeyView>,
    /// The connection dropped and the host keeps the member's place while it reconnects.
    pub away: bool,
    /// The member's alien, as named options. The UI draws it from these alone.
    pub avatar: Avatar,
    /// The song on stage is one of this member's favorites.
    pub loves_current: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ModeView {
    Open,
    Elected,
    RoundRobin { turn_ms: u64 },
    Queue,
}

/// Whether a queue entry plays again: `{"kind":"off"}`, `{"kind":"times","more":2}` or
/// `{"kind":"loop"}`. The UI sends the same shape back in `setRepeat`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RepeatView {
    Off,
    Times { more: u8 },
    Loop,
}

impl From<Repeat> for RepeatView {
    fn from(r: Repeat) -> Self {
        match r {
            Repeat::Off => RepeatView::Off,
            Repeat::Times(more) => RepeatView::Times { more },
            Repeat::Loop => RepeatView::Loop,
        }
    }
}

impl From<RepeatView> for Repeat {
    fn from(r: RepeatView) -> Self {
        match r {
            RepeatView::Off => Repeat::Off,
            RepeatView::Times { more } => Repeat::Times(more),
            RepeatView::Loop => Repeat::Loop,
        }
    }
}

/// How a queued track sounds: `{"speed":125,"pitch":null,"bassDb":0,"reverb":0}`, where a null
/// pitch moves with the speed and a number of semitones sets it apart. The UI sends the same shape
/// back in `setEffects`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EffectsView {
    pub speed: u16,
    pub pitch: Option<i8>,
    pub bass_db: u8,
    pub reverb: u8,
}

impl From<Effects> for EffectsView {
    fn from(e: Effects) -> Self {
        Self {
            speed: e.speed,
            pitch: e.pitch,
            bass_db: e.bass_db,
            reverb: e.reverb,
        }
    }
}

impl From<EffectsView> for Effects {
    fn from(e: EffectsView) -> Self {
        Self {
            speed: e.speed,
            pitch: e.pitch,
            bass_db: e.bass_db,
            reverb: e.reverb,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    pub id: u32,
    pub owner: u8,
    pub title: String,
    pub duration_ms: Option<u32>,
    pub repeat: RepeatView,
    pub effects: EffectsView,
    /// For my own entry that has a link: the id (`favorites::link_id`) of its link's library key,
    /// which an entry of the library list (`EntryView.link_key`) shares once it is kept. Never
    /// the link itself. None for anything the user cannot keep: set by `commands::with_links`.
    pub keep_key: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StageKindView {
    Live,
    Queued,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RoleView {
    Owner,
    Host,
    Guest,
}

/// The controls the stage bar may draw, from [`stage_controls`].
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CanView {
    pub skip: bool,
    pub volume: bool,
    /// Loop: `setRepeat` on the entry on stage.
    pub repeat: bool,
    /// Effects: `setEffects` on the entry on stage.
    pub effects: bool,
    /// The line moves my own track on stage: `seek_queue`.
    pub seek: bool,
    pub next: bool,
    pub previous: bool,
    pub play_pause: bool,
}

/// A media key on the stage bar, as the UI names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionName {
    Next,
    Previous,
    PlayPause,
}

impl From<ActionName> for MediaAction {
    fn from(a: ActionName) -> Self {
        match a {
            ActionName::Next => MediaAction::Next,
            ActionName::Previous => MediaAction::Previous,
            ActionName::PlayPause => MediaAction::PlayPause,
        }
    }
}

impl From<MediaAction> for ActionName {
    fn from(a: MediaAction) -> Self {
        match a {
            MediaAction::Next => ActionName::Next,
            MediaAction::Previous => ActionName::Previous,
            MediaAction::PlayPause => ActionName::PlayPause,
        }
    }
}

/// How a press of this member's went, as `room://pressed`. `message` is set when it did not
/// happen.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PressedView {
    pub key: KeyView,
    pub action: ActionName,
    pub message: Option<String>,
}

pub fn pressed_view(key: StreamKey, action: MediaAction, result: MediaResult) -> PressedView {
    PressedView {
        key: key.into(),
        action: action.into(),
        message: press_text(result).map(str::to_owned),
    }
}

/// A short sentence for a press that did not happen, or none when it did.
pub fn press_text(r: MediaResult) -> Option<&'static str> {
    Some(match r {
        MediaResult::Done => return None,
        MediaResult::NotOnStage => "That share is no longer on stage.",
        MediaResult::NotAllowed => "Only the host and the sharer can control this player.",
        MediaResult::Unsupported => "The player can't do that right now.",
        MediaResult::TooFast => "Too fast. Try again in a moment.",
        MediaResult::NoAnswer => "The player did not answer.",
        MediaResult::NoPlayer => "No player to control.",
        MediaResult::Refused => "The player said no.",
    })
}

/// What is on stage, for the stage card and its control bar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NowPlayingView {
    /// The member is `key.member`.
    pub key: KeyView,
    pub kind: StageKindView,
    pub role: RoleView,
    /// The queue entry's full title, else the source label.
    pub title: String,
    pub source_kind: KindView,
    pub entry: Option<u32>,
    /// Which play of the entry this is, counting from 0. A repeat is a new play, so the elapsed
    /// time starts again.
    pub play: u32,
    pub duration_ms: Option<u32>,
    /// Whether the entry on stage plays again. Off for a live share.
    pub repeat: RepeatView,
    /// How the entry on stage sounds. None of them for a live share.
    pub effects: EffectsView,
    pub can: CanView,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RoomView {
    pub me: u8,
    pub host: u8,
    /// Who takes over when the host leaves, if anyone can.
    pub next_host: Option<u8>,
    /// The member the host picked to take over, if it picked one.
    pub heir: Option<u8>,
    /// Snapshots order by (term, epoch). A new host's epoch can be lower than its last host's.
    pub term: u64,
    pub epoch: u64,
    pub mode: ModeView,
    pub stage: Option<KeyView>,
    pub members: Vec<MemberView>,
    pub queue: Vec<QueueView>,
    pub now_playing: Option<NowPlayingView>,
    /// When the stage plays my queued download: its link's id (`favorites::link_id`), so the
    /// stage card's heart tells two links with one title apart. Never the link itself.
    pub stage_link: Option<String>,
    /// `Some` exactly while the room's round robin plays turns (an `audiomosh/21` host).
    pub turns: Option<TurnsView>,
}

/// What happened to one slot, as `turns::Mark`.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MarkView {
    Ended,
    Skipped,
    Absent,
    Paused,
    Cut,
    Limit,
    Passed,
    Stopped,
    Dropped,
    Left,
}

impl From<turns::Mark> for MarkView {
    fn from(m: turns::Mark) -> Self {
        match m {
            turns::Mark::Ended => MarkView::Ended,
            turns::Mark::Skipped => MarkView::Skipped,
            turns::Mark::Absent => MarkView::Absent,
            turns::Mark::Paused => MarkView::Paused,
            turns::Mark::Cut => MarkView::Cut,
            turns::Mark::Limit => MarkView::Limit,
            turns::Mark::Passed => MarkView::Passed,
            turns::Mark::Stopped => MarkView::Stopped,
            turns::Mark::Dropped => MarkView::Dropped,
            turns::Mark::Left => MarkView::Left,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockView {
    pub member: u8,
    pub slots: u8,
}

/// What a slot is: `{"kind":"song"}` or `{"kind":"time","ms":30000,"cut":false}`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SlotView {
    Song,
    Time { ms: u64, cut: bool },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FollowsView {
    InTurn,
    Snake,
}

/// How the room plays its turns. The UI sends the same shape back in `setTurns`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    pub blocks: Vec<BlockView>,
    /// `Some` while the row follows the room as a preset fills it.
    pub follows: Option<FollowsView>,
    pub each: u8,
    pub shuffle: bool,
    pub slot: SlotView,
    pub long_song_ms: u32,
}

impl From<&TurnRule> for RuleView {
    fn from(r: &TurnRule) -> Self {
        RuleView {
            blocks: r
                .sequence
                .blocks
                .iter()
                .map(|b| BlockView {
                    member: b.member.0,
                    slots: b.slots,
                })
                .collect(),
            follows: r.sequence.follows.map(|p| match p {
                Preset::InTurn => FollowsView::InTurn,
                Preset::Snake => FollowsView::Snake,
            }),
            each: r.sequence.each,
            shuffle: r.sequence.shuffle,
            slot: match r.slot {
                Slot::Song => SlotView::Song,
                Slot::Time { ms, cut } => SlotView::Time { ms, cut },
            },
            long_song_ms: r.long_song_ms,
        }
    }
}

impl From<RuleView> for TurnRule {
    fn from(r: RuleView) -> Self {
        TurnRule {
            sequence: Sequence {
                blocks: r
                    .blocks
                    .into_iter()
                    .map(|b| Block {
                        member: MemberIdx(b.member),
                        slots: b.slots,
                    })
                    .collect(),
                follows: r.follows.map(|f| match f {
                    FollowsView::InTurn => Preset::InTurn,
                    FollowsView::Snake => Preset::Snake,
                }),
                each: r.each,
                shuffle: r.shuffle,
            },
            slot: match r.slot {
                SlotView::Song => Slot::Song,
                SlotView::Time { ms, cut } => Slot::Time { ms, cut },
            },
            long_song_ms: r.long_song_ms,
        }
    }
}

/// One block as it plays: `member` is None once its member left.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PlayedView {
    pub member: Option<u8>,
    pub slots: u8,
    pub marks: Vec<MarkView>,
}

impl From<&Played> for PlayedView {
    fn from(p: &Played) -> Self {
        PlayedView {
            member: p.member.map(|m| m.0),
            slots: p.slots,
            marks: p.marks.iter().copied().map(Into::into).collect(),
        }
    }
}

fn played(round: &[Played]) -> Vec<PlayedView> {
    round.iter().map(Into::into).collect()
}

/// Round robin's turns for the UI. See `app/src/lib/api.ts`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TurnsView {
    /// The rule this round plays.
    pub rule: RuleView,
    /// A saved change, which plays from the next round.
    pub next: Option<RuleView>,
    pub round: u32,
    /// This round in play order.
    pub now: Vec<PlayedView>,
    /// The block on stage, or about to be.
    pub at: u8,
    /// Up to 3 rounds before this one, oldest first.
    pub past: Vec<Vec<PlayedView>>,
    /// The room's members in join order: the first is "A", the second "B".
    pub order: Vec<u8>,
    pub on_stage: Option<u8>,
    pub next_up: Option<u8>,
    pub songs_done: u8,
    pub slots_left: u8,
    /// Nobody in the sequence is ready.
    pub idle: bool,
    /// Time slots: the time is up and the turn waits for the song.
    pub finishing: bool,
    /// Time slots: the turn's whole length, for the time bar.
    pub turn_ms: Option<u64>,
    /// Time slots: the deadline less `now_ms`, on the clock the turns live on.
    pub time_left_ms: Option<u64>,
}

/// The room as turns need it, as `room.rs` builds it: members in join order, each ready when
/// connected with a queued song or a live share.
fn roster(s: &RoomState) -> Vec<(MemberIdx, bool)> {
    let mut order: Vec<_> = s.members.iter().collect();
    order.sort_by_key(|&(&i, m)| (m.joined, i));
    order
        .into_iter()
        .map(|(&i, m)| {
            let share = m.sources.keys().any(|id| *id != SourceId::QUEUE);
            (i, !m.is_away() && (s.has_queued(i) || share))
        })
        .collect()
}

/// `turns` as the UI sees them. `now_ms` is the clock they live on: the host's own on the host
/// (`RoomState::clock`), `mosh_engine::turns_clock_ms()` on a guest.
fn turns_view(s: &RoomState, turns: &Turns, now_ms: u64) -> TurnsView {
    let roster: Vec<(MemberIdx, bool)> = roster(s);
    let roster: &Roster = &roster;
    let idle = matches!(turns.phase, Phase::Idle);
    let timed = match (turns.phase, turns.rule.slot) {
        (Phase::Timed { .. } | Phase::Finishing { .. }, Slot::Time { ms, .. }) => {
            let slots = turns
                .now
                .get(usize::from(turns.at))
                .map_or(0, |p| u64::from(p.slots));
            Some(slots * ms)
        }
        _ => None,
    };
    let time_left_ms = match turns.phase {
        Phase::Timed { .. } => turns.deadline_ms().map(|d| d.saturating_sub(now_ms)),
        Phase::Finishing { .. } => Some(0),
        _ => None,
    };
    TurnsView {
        rule: (&turns.rule).into(),
        next: turns.next.as_ref().map(Into::into),
        round: turns.round,
        now: played(&turns.now),
        at: turns.at,
        past: turns.past.iter().map(|r| played(r)).collect(),
        order: roster.iter().map(|&(m, _)| m.0).collect(),
        on_stage: turns.on_stage().map(|m| m.0),
        next_up: turns.next_up(roster).map(|m| m.0),
        songs_done: turns.songs_done(),
        slots_left: turns.slots_left(),
        idle,
        finishing: matches!(turns.phase, Phase::Finishing { .. }),
        turn_ms: timed,
        time_left_ms,
    }
}

fn short_id(p: &PeerId) -> String {
    p.0[..4].iter().map(|b| format!("{b:02x}")).collect()
}

fn kind_view(k: SourceKind) -> KindView {
    match k {
        SourceKind::Apps => KindView::Apps,
        SourceKind::System => KindView::System,
        SourceKind::Device => KindView::Device,
        SourceKind::File => KindView::File,
    }
}

fn now_playing(s: &RoomState, me: MemberIdx) -> Option<NowPlayingView> {
    let c = stage_controls(s, me)?;
    let source = s.members.get(&c.key.member)?.sources.get(&c.key.source)?;
    let entry = c.entry.and_then(|id| s.queue.iter().find(|e| e.id == id));
    Some(NowPlayingView {
        key: c.key.into(),
        kind: match c.kind {
            StageKind::Live => StageKindView::Live,
            StageKind::Queued => StageKindView::Queued,
        },
        role: match c.role {
            Role::Owner => RoleView::Owner,
            Role::Host => RoleView::Host,
            Role::Guest => RoleView::Guest,
        },
        title: entry.map_or_else(|| source.label.clone(), |e| e.title.clone()),
        source_kind: kind_view(source.kind),
        entry: c.entry,
        play: entry.map_or(0, |e| e.played),
        duration_ms: entry.and_then(|e| e.duration_ms),
        repeat: entry.map_or(RepeatView::Off, |e| e.repeat.into()),
        effects: entry.map_or(Effects::NONE, |e| e.effects).into(),
        can: CanView {
            skip: c.skip,
            volume: c.volume,
            repeat: c.repeat,
            effects: c.effects,
            seek: c.seek,
            next: c.next,
            previous: c.previous,
            play_pause: c.play_pause,
        },
    })
}

pub fn room_view(s: &RoomState, me: MemberIdx) -> RoomView {
    RoomView {
        me: me.0,
        host: s.host.0,
        next_host: move_target(s).map(|m| m.0),
        heir: s.heir.map(|m| m.0),
        term: s.term,
        epoch: s.epoch,
        mode: match s.mode {
            Mode::Open => ModeView::Open,
            Mode::Elected => ModeView::Elected,
            Mode::RoundRobin { turn_ms, .. } => ModeView::RoundRobin { turn_ms },
            Mode::Queue => ModeView::Queue,
        },
        stage: s.stage.map(Into::into),
        members: s
            .members
            .iter()
            .map(|(idx, m)| MemberView {
                idx: idx.0,
                name: m.name.clone(),
                peer_short: short_id(&m.peer),
                sources: m
                    .sources
                    .iter()
                    .map(|(id, info)| SourceView {
                        id: id.0,
                        label: info.label.clone(),
                        kind: kind_view(info.kind),
                    })
                    .collect(),
                vote: m.vote.map(Into::into),
                away: m.is_away(),
                avatar: m.avatar,
                loves_current: m.loves_current,
            })
            .collect(),
        queue: s
            .queue
            .iter()
            .map(|e| QueueView {
                id: e.id,
                owner: e.owner.0,
                title: e.title.clone(),
                duration_ms: e.duration_ms,
                repeat: e.repeat.into(),
                effects: e.effects.into(),
                keep_key: None,
            })
            .collect(),
        now_playing: now_playing(s, me),
        stage_link: None,
        turns: s.turns.as_ref().map(|t| {
            let now_ms = if me == s.host {
                s.clock.0
            } else {
                mosh_engine::turns_clock_ms()
            };
            turns_view(s, t, now_ms)
        }),
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ModeName {
    Open,
    Elected,
    RoundRobin,
    Queue,
}

impl ModeName {
    pub fn kind(self, turn_ms: Option<u64>) -> Result<ModeKind, String> {
        Ok(match self {
            ModeName::Open => ModeKind::Open,
            ModeName::Elected => ModeKind::Elected,
            ModeName::Queue => ModeKind::Queue,
            ModeName::RoundRobin => {
                let ms = turn_ms.ok_or("round robin needs a turn length")?;
                let range = mosh_core::wire::MIN_TURN_MS..=mosh_core::wire::MAX_TURN_MS;
                if !range.contains(&ms) {
                    return Err("turn length must be 10 seconds to 60 minutes".into());
                }
                ModeKind::RoundRobin { turn_ms: ms }
            }
        })
    }
}

/// The host's refusal in words for the UI. Most of `Reject`'s own messages read well already.
pub fn reject_text(r: &Reject) -> String {
    match r {
        Reject::UnknownStream(k) if k.source == SourceId::QUEUE => {
            "That queue could not start.".into()
        }
        Reject::UnknownStream(_) => "That stream is no longer shared.".into(),
        Reject::UnknownQueueEntry(_) => "That queue entry is gone.".into(),
        r => {
            let mut s = r.to_string();
            s[..1].make_ascii_uppercase();
            s.push('.');
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::ids::PeerAddr;
    use mosh_core::room::{Effects, Intent, Repeat, SourceInfo, apply, join};

    #[test]
    fn the_view_has_the_documented_shape() {
        let mut s = RoomState::default();
        let host = join(
            &mut s,
            PeerId([0xab; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let guest = join(
            &mut s,
            PeerId([0x01; 32]),
            "guest".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let info = SourceInfo {
            label: "tone".into(),
            kind: SourceKind::Device,
            remote: Default::default(),
        };
        apply(&mut s, guest, Intent::Publish(SourceId(3), info), 0).unwrap();
        apply(
            &mut s,
            host,
            Intent::SetMode(ModeKind::RoundRobin { turn_ms: 30_000 }),
            0,
        )
        .unwrap();
        let v = serde_json::to_value(room_view(&s, guest)).unwrap();
        assert_eq!((v["me"].as_u64(), v["host"].as_u64()), (Some(1), Some(0)));
        assert_eq!(
            (v["nextHost"].as_u64(), v["heir"].as_u64()),
            (Some(1), None)
        );
        assert_eq!(v["term"], 0);
        assert_eq!(
            v["mode"],
            serde_json::json!({"kind": "roundRobin", "turnMs": 30_000})
        );
        assert_eq!(v["members"][0]["peerShort"], "abababab");
        assert_eq!(
            v["members"][1]["sources"][0],
            serde_json::json!({"id": 3, "label": "tone", "kind": "device"})
        );
        assert_eq!(v["stage"], serde_json::json!({"member": 1, "source": 3}));
        assert_eq!(v["queue"], serde_json::json!([]));
        assert_eq!(
            v["nowPlaying"],
            serde_json::json!({
                "key": {"member": 1, "source": 3},
                "kind": "live",
                "role": "owner",
                "title": "tone",
                "sourceKind": "device",
                "entry": null,
                "play": 0,
                "durationMs": null,
                "repeat": {"kind": "off"},
                "effects": {"speed": 100, "pitch": null, "bassDb": 0, "reverb": 0},
                "can": {"skip": false, "volume": false, "repeat": false, "effects": false, "seek": false, "next": false, "previous": false, "playPause": false},
            })
        );
        assert_eq!(
            room_view(&s, host).now_playing.unwrap().role,
            RoleView::Host
        );
    }

    #[test]
    fn a_queued_track_shows_its_full_title_and_length() {
        let mut s = RoomState::default();
        let host = join(
            &mut s,
            PeerId([0xab; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let guest = join(
            &mut s,
            PeerId([0x01; 32]),
            "guest".into(),
            PeerAddr::default(),
        )
        .unwrap();
        apply(&mut s, host, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        let title = "t".repeat(100);
        let duration_ms = Some(61_000);
        let queued = Intent::Enqueue {
            title: title.clone(),
            duration_ms,
        };
        apply(&mut s, guest, queued, 0).unwrap();
        let info = SourceInfo {
            label: title[..64].into(),
            kind: SourceKind::File,
            remote: Default::default(),
        };
        apply(&mut s, guest, Intent::Publish(SourceId::QUEUE, info), 0).unwrap();
        let np = room_view(&s, host).now_playing.unwrap();
        assert_eq!(np.kind, StageKindView::Queued);
        assert_eq!((np.title, np.duration_ms), (title, duration_ms));
        assert_eq!(np.entry, Some(s.queue[0].id));
        assert_eq!(
            np.can,
            CanView {
                skip: true,
                volume: true,
                repeat: true,
                effects: true,
                seek: false,
                next: false,
                previous: false,
                play_pause: false,
            }
        );
        let mine = room_view(&s, guest).now_playing.unwrap();
        assert!(mine.can.seek, "the owner moves its own track");
        assert_eq!(room_view(&RoomState::default(), host).now_playing, None);
    }

    #[test]
    fn a_live_share_holding_a_queue_stage_shows_no_effects() {
        // Queue mode with the queue empty: the guest's share holds the stage. A track queued with
        // effects waits for its owner to publish, and its effects stay off the share's card.
        let mut s = RoomState::default();
        let host = join(
            &mut s,
            PeerId([0xab; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let guest = join(&mut s, PeerId([1; 32]), "guest".into(), PeerAddr::default()).unwrap();
        let info = SourceInfo {
            label: "my apps".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        apply(&mut s, guest, Intent::Publish(SourceId(0), info), 0).unwrap();
        apply(&mut s, host, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        let share = Some(StreamKey {
            member: guest,
            source: SourceId(0),
        });
        assert_eq!((s.stage, s.fallback), (share, share));
        let queued = Intent::Enqueue {
            title: "song".into(),
            duration_ms: Some(1_000),
        };
        apply(&mut s, host, queued, 0).unwrap();
        let effects = Effects {
            speed: 125,
            pitch: Some(2),
            ..Effects::NONE
        };
        let id = s.queue[0].id;
        apply(&mut s, host, Intent::SetEffects { id, effects }, 0).unwrap();
        assert_eq!(s.stage, share, "the share keeps the stage");
        for me in [host, guest] {
            let np = room_view(&s, me).now_playing.unwrap();
            assert_eq!((np.kind, np.entry), (StageKindView::Live, None));
            assert_eq!(np.effects, Effects::NONE.into());
            assert!(!np.can.effects);
        }
        let v = serde_json::to_value(room_view(&s, host)).unwrap();
        assert_eq!(v["queue"][0]["effects"]["pitch"], 2);
    }

    #[test]
    fn a_repeat_shows_on_the_stage_and_in_the_queue_for_everyone() {
        let mut s = RoomState::default();
        let host = join(
            &mut s,
            PeerId([0xab; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let guest = join(&mut s, PeerId([1; 32]), "guest".into(), PeerAddr::default()).unwrap();
        let other = join(&mut s, PeerId([2; 32]), "other".into(), PeerAddr::default()).unwrap();
        apply(&mut s, host, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        for _ in 0..2 {
            let queued = Intent::Enqueue {
                title: "song".into(),
                duration_ms: None,
            };
            apply(&mut s, guest, queued, 0).unwrap();
        }
        let info = SourceInfo {
            label: "song".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        };
        apply(&mut s, guest, Intent::Publish(SourceId::QUEUE, info), 0).unwrap();
        let (a, b) = (s.queue[0].id, s.queue[1].id);
        let set = |id, repeat| Intent::SetRepeat { id, repeat };
        apply(&mut s, guest, set(a, Repeat::Loop), 0).unwrap();
        apply(&mut s, guest, set(b, Repeat::Times(2)), 0).unwrap();
        let ended = Intent::TrackEnded { id: a, play: 0 };
        apply(&mut s, guest, ended, 0).unwrap();
        let v = serde_json::to_value(room_view(&s, other)).unwrap();
        assert_eq!(v["queue"][0]["repeat"], serde_json::json!({"kind": "loop"}));
        assert_eq!(
            v["queue"][1]["repeat"],
            serde_json::json!({"kind": "times", "more": 2})
        );
        let np = &v["nowPlaying"];
        assert_eq!(
            (np["entry"].as_u64(), np["play"].as_u64()),
            (Some(a.into()), Some(1))
        );
        assert_eq!(np["repeat"], serde_json::json!({"kind": "loop"}));
        assert_eq!(
            np["can"]["repeat"], false,
            "only the owner and the host loop it"
        );
        for who in [host, guest] {
            assert!(room_view(&s, who).now_playing.unwrap().can.repeat);
        }
        let back: RepeatView = serde_json::from_str(r#"{"kind":"times","more":3}"#).unwrap();
        assert_eq!(Repeat::from(back), Repeat::Times(3));
    }

    #[test]
    fn effects_show_on_the_stage_and_in_the_queue_for_everyone() {
        let mut s = RoomState::default();
        let host = join(
            &mut s,
            PeerId([0xab; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let guest = join(&mut s, PeerId([1; 32]), "guest".into(), PeerAddr::default()).unwrap();
        let other = join(&mut s, PeerId([2; 32]), "other".into(), PeerAddr::default()).unwrap();
        apply(&mut s, host, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        let queued = Intent::Enqueue {
            title: "song".into(),
            duration_ms: Some(40_000),
        };
        apply(&mut s, guest, queued, 0).unwrap();
        let info = SourceInfo {
            label: "song".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        };
        apply(&mut s, guest, Intent::Publish(SourceId::QUEUE, info), 0).unwrap();
        let slowed = Effects {
            speed: 85,
            pitch: None,
            bass_db: 0,
            reverb: 40,
        };
        let id = s.queue[0].id;
        apply(
            &mut s,
            guest,
            Intent::SetEffects {
                id,
                effects: slowed,
            },
            0,
        )
        .unwrap();
        let v = serde_json::to_value(room_view(&s, other)).unwrap();
        let shown = serde_json::json!({"speed": 85, "pitch": null, "bassDb": 0, "reverb": 40});
        assert_eq!(v["queue"][0]["effects"], shown);
        assert_eq!(v["nowPlaying"]["effects"], shown);
        assert_eq!(
            v["nowPlaying"]["can"]["effects"], false,
            "only the owner and the host change them"
        );
        for who in [host, guest] {
            assert!(room_view(&s, who).now_playing.unwrap().can.effects);
        }
        let back: EffectsView = serde_json::from_value(shown).unwrap();
        assert_eq!(Effects::from(back), slowed);
    }

    #[test]
    fn the_stage_offers_the_keys_the_sharer_lets_this_member_press() {
        use mosh_core::remote::{Can, Remote};
        let mut s = RoomState::default();
        let mut add = |n: u8| {
            join(
                &mut s,
                PeerId([n; 32]),
                format!("m{n}").into(),
                PeerAddr::default(),
            )
        };
        let (host, sharer, guest) = (add(1).unwrap(), add(2).unwrap(), add(3).unwrap());
        let mut info = SourceInfo {
            label: "Spotify".into(),
            kind: SourceKind::Apps,
            remote: Remote {
                can: Can {
                    next: true,
                    previous: false,
                    play_pause: true,
                },
                guests: false,
            },
        };
        apply(
            &mut s,
            sharer,
            Intent::Publish(SourceId(0), info.clone()),
            0,
        )
        .unwrap();
        let keys = |s: &RoomState, who| {
            let c = room_view(s, who).now_playing.unwrap().can;
            (c.next, c.previous, c.play_pause)
        };
        assert_eq!(keys(&s, host), (true, false, true));
        assert_eq!(keys(&s, sharer), (true, false, true));
        assert_eq!(keys(&s, guest), (false, false, false));
        info.remote.guests = true;
        apply(&mut s, sharer, Intent::Publish(SourceId(0), info), 0).unwrap();
        assert_eq!(keys(&s, guest), (true, false, true));
        let v = serde_json::to_value(room_view(&s, guest)).unwrap();
        assert_eq!(v["nowPlaying"]["can"]["playPause"], true);
    }

    #[test]
    fn a_press_that_did_not_happen_says_why() {
        let key = StreamKey {
            member: MemberIdx(1),
            source: SourceId(0),
        };
        let done = pressed_view(key, MediaAction::Next, MediaResult::Done);
        assert_eq!(
            serde_json::to_value(&done).unwrap(),
            serde_json::json!({"key": {"member": 1, "source": 0}, "action": "next", "message": null})
        );
        let no = pressed_view(key, MediaAction::PlayPause, MediaResult::NotAllowed);
        assert_eq!(no.action, ActionName::PlayPause);
        assert_eq!(
            no.message.as_deref(),
            Some("Only the host and the sharer can control this player.")
        );
        for r in [
            MediaResult::NotOnStage,
            MediaResult::NotAllowed,
            MediaResult::Unsupported,
            MediaResult::TooFast,
            MediaResult::NoAnswer,
            MediaResult::NoPlayer,
            MediaResult::Refused,
        ] {
            let text = press_text(r).unwrap();
            assert!(text.ends_with('.') && text.len() < 60, "{text}");
        }
    }

    #[test]
    fn a_refusal_reads_as_a_sentence() {
        let key = StreamKey {
            member: MemberIdx(1),
            source: SourceId(0),
        };
        let gone = reject_text(&Reject::UnknownStream(key));
        assert_eq!(gone, "That stream is no longer shared.");
        let queue = StreamKey {
            source: SourceId::QUEUE,
            ..key
        };
        let late = reject_text(&Reject::UnknownStream(queue));
        assert_eq!(late, "That queue could not start.");
        assert_eq!(
            reject_text(&Reject::WrongMode),
            "Not allowed in the current mode."
        );
        assert!(!reject_text(&Reject::UnknownQueueEntry(4)).contains('4'));
    }

    #[test]
    fn the_host_is_whoever_the_state_names() {
        let mut s = RoomState::default();
        join(&mut s, PeerId([9; 32]), "h".into(), PeerAddr::default()).unwrap();
        let a = join(&mut s, PeerId([1; 32]), "a".into(), PeerAddr::default()).unwrap();
        let b = join(&mut s, PeerId([2; 32]), "b".into(), PeerAddr::default()).unwrap();
        mosh_core::room::move_host(&mut s, a).unwrap();
        let v = room_view(&s, b);
        assert_eq!((v.host, v.next_host, v.term), (a.0, Some(b.0), 1));
        assert!(v.members.iter().all(|m| m.idx != 0), "the old host is gone");
    }

    /// A host and two guests: the host shares nothing, guest 1 shares source 3, guest 2 nothing.
    fn turns_room(rule: TurnRule) -> (RoomState, MemberIdx, MemberIdx) {
        let mut s = RoomState::default();
        let host = join(&mut s, PeerId([0xab; 32]), "h".into(), PeerAddr::default()).unwrap();
        let a = join(&mut s, PeerId([1; 32]), "a".into(), PeerAddr::default()).unwrap();
        let info = SourceInfo {
            label: "tone".into(),
            kind: SourceKind::Device,
            remote: Default::default(),
        };
        apply(&mut s, a, Intent::Publish(SourceId(3), info), 0).unwrap();
        apply(&mut s, host, Intent::SetTurns { rule, seed: 7 }, 1_000).unwrap();
        (s, host, a)
    }

    fn rule(slot: Slot) -> TurnRule {
        TurnRule {
            sequence: Sequence::preset(Preset::InTurn, &[MemberIdx(0), MemberIdx(1)], 2, false),
            slot,
            long_song_ms: 600_000,
        }
    }

    #[test]
    fn round_robin_carries_its_turns_in_the_documented_shape() {
        let (s, host, a) = turns_room(rule(Slot::Song));
        let v = serde_json::to_value(room_view(&s, host)).unwrap();
        let t = &v["turns"];
        assert_eq!(
            t["rule"],
            serde_json::json!({
                "blocks": [{"member": 0, "slots": 2}, {"member": 1, "slots": 2}],
                "follows": "inTurn",
                "each": 2,
                "shuffle": false,
                "slot": {"kind": "song"},
                "longSongMs": 600_000,
            })
        );
        assert_eq!(t["next"], serde_json::Value::Null);
        assert_eq!((t["round"].as_u64(), t["at"].as_u64()), (Some(1), Some(1)));
        assert_eq!(t["order"], serde_json::json!([0, 1]));
        assert_eq!(
            t["now"][0],
            serde_json::json!({"member": 0, "slots": 2, "marks": ["absent", "absent"]})
        );
        assert_eq!(
            t["now"][1],
            serde_json::json!({"member": 1, "slots": 2, "marks": []})
        );
        assert_eq!(
            (t["onStage"].as_u64(), t["nextUp"].as_u64()),
            (Some(1), Some(1))
        );
        assert_eq!(
            (t["songsDone"].as_u64(), t["slotsLeft"].as_u64()),
            (Some(0), Some(2))
        );
        assert_eq!(
            (t["idle"].as_bool(), t["finishing"].as_bool()),
            (Some(false), Some(false))
        );
        assert_eq!(
            (&t["turnMs"], &t["timeLeftMs"]),
            (&serde_json::Value::Null, &serde_json::Value::Null)
        );
        assert_eq!(room_view(&s, a).turns, room_view(&s, host).turns);
    }

    #[test]
    fn a_mode_without_turns_has_none() {
        let mut s = RoomState::default();
        join(&mut s, PeerId([9; 32]), "h".into(), PeerAddr::default()).unwrap();
        assert_eq!(room_view(&s, MemberIdx(0)).turns, None);
        let v = serde_json::to_value(room_view(&s, MemberIdx(0))).unwrap();
        assert_eq!(v["turns"], serde_json::Value::Null);
    }

    #[test]
    fn time_slots_give_the_turn_length_and_the_time_left() {
        let (mut s, host, _) = turns_room(rule(Slot::Time {
            ms: 30_000,
            cut: false,
        }));
        let t = room_view(&s, host).turns.unwrap();
        assert_eq!((t.turn_ms, t.time_left_ms), (Some(60_000), Some(60_000)));
        mosh_core::room::tick(&mut s, 21_000);
        let t = room_view(&s, host).turns.unwrap();
        assert_eq!(
            (t.turn_ms, t.time_left_ms, t.finishing),
            (Some(60_000), Some(40_000), false)
        );
        mosh_core::room::tick(&mut s, 70_000);
        let t = room_view(&s, host).turns.unwrap();
        assert_eq!(
            (t.finishing, t.time_left_ms),
            (true, Some(0)),
            "the time is up, the song finishes"
        );
    }

    #[test]
    fn a_guest_counts_the_time_left_on_the_clock_the_turns_landed_on() {
        let (host_state, _, a) = turns_room(rule(Slot::Time {
            ms: 30_000,
            cut: false,
        }));
        let sent = host_state.turns_at(11_000).unwrap();
        assert_eq!(sent.ran_ms, 10_000);
        let mut guest = host_state.clone();
        guest.turns = None;
        mosh_core::room::accept_turns(&mut guest, Some(sent), mosh_engine::turns_clock_ms());
        let left = room_view(&guest, a).turns.unwrap().time_left_ms.unwrap();
        assert!((49_000..=50_000).contains(&left), "{left}");
    }

    #[test]
    fn a_rule_goes_to_the_room_and_back() {
        let r = rule(Slot::Time {
            ms: 45_000,
            cut: true,
        });
        let view = RuleView::from(&r);
        assert_eq!(TurnRule::from(view.clone()), r);
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(serde_json::from_value::<RuleView>(json).unwrap(), view);
        let custom = TurnRule {
            sequence: Sequence {
                blocks: vec![Block {
                    member: MemberIdx(1),
                    slots: 3,
                }],
                follows: None,
                each: 1,
                shuffle: true,
            },
            slot: Slot::Song,
            long_song_ms: 300_000,
        };
        assert_eq!(TurnRule::from(RuleView::from(&custom)), custom);
        assert_eq!(RuleView::from(&custom).follows, None);
    }

    #[test]
    fn marks_are_named_in_camel_case() {
        let all = [
            (turns::Mark::Ended, "ended"),
            (turns::Mark::Skipped, "skipped"),
            (turns::Mark::Absent, "absent"),
            (turns::Mark::Paused, "paused"),
            (turns::Mark::Cut, "cut"),
            (turns::Mark::Limit, "limit"),
            (turns::Mark::Passed, "passed"),
            (turns::Mark::Stopped, "stopped"),
            (turns::Mark::Dropped, "dropped"),
            (turns::Mark::Left, "left"),
        ];
        for (m, name) in all {
            assert_eq!(serde_json::to_value(MarkView::from(m)).unwrap(), name);
        }
    }

    #[test]
    fn a_rule_that_does_not_fit_the_room_says_so() {
        let mut bad = RuleView::from(&rule(Slot::Song));
        bad.each = 10;
        assert!(TurnRule::from(bad).check(&[MemberIdx(0)]).is_err());
        assert_eq!(
            reject_text(&Reject::BadTurns),
            "Those turns do not fit the room."
        );
    }

    #[test]
    fn a_round_robin_turn_is_checked() {
        assert!(ModeName::RoundRobin.kind(None).is_err());
        assert!(ModeName::RoundRobin.kind(Some(9_999)).is_err());
        assert!(ModeName::RoundRobin.kind(Some(3_600_001)).is_err());
        assert_eq!(
            ModeName::RoundRobin.kind(Some(60_000)),
            Ok(ModeKind::RoundRobin { turn_ms: 60_000 })
        );
        assert_eq!(ModeName::Queue.kind(None), Ok(ModeKind::Queue));
    }
}
