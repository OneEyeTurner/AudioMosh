//! What the UI sees: the room state in camelCase, built in one place from [`RoomState`].
//!
//! Every string here came from a peer. The UI draws each one isolated.

use mosh_core::avatar::Avatar;
use mosh_core::controls::{Role, StageControls, StageKind, stage_controls};
use mosh_core::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use mosh_core::look::Look;
use mosh_core::looks::{Laser, Looks};
use mosh_core::mark::StageMark;
use mosh_core::remote::{MediaAction, MediaResult};
use mosh_core::room::{
    Effects, Mode, ModeKind, Reject, Repeat, RoomState, SourceKind, move_target, queue_next,
};
use mosh_core::saucer::{Saucer, SaucerLook};
use mosh_core::temper::{Temperament, Tint};
use mosh_core::wire::Version;
use mosh_engine::LooksTable;
use mosh_engine::TransferError;
use serde::{Deserialize, Serialize};

pub mod turns;

use turns::{TurnsView, turns_view};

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
    /// The member's look as its 19 bytes: its looks' alien over `avatar`, or `avatar`'s own look
    /// from a member that sends none.
    pub look: Look,
    /// The song on stage is one of this member's favorites.
    pub loves_current: bool,
    /// The host checked that a Discord account holds this member's device. The view never says
    /// which account.
    pub verified: bool,
    /// The member's five traits as it shares them, or `None` from a member that shares none (a
    /// peer on an older version, or one that has not said yet).
    pub temperament: Option<Temperament>,
    /// How the member's bubbles are tinted, the default for one that set none.
    pub tint: Tint,
    /// The mark the member's alien wears while it is on stage: its pick from the looks table, or
    /// the ring for a member the table does not list or whose mark this build does not know.
    pub stage_mark: StageMark,
    /// The saucer the member's alien flies, always whole: its looks' parts, and its alien's own
    /// for each part the looks leave out, or all of them for a member the table does not list.
    pub saucer: Saucer,
    /// The same saucer with every part, 13 numbers: the looks' saucer look over the #153 saucer
    /// above, or `SaucerLook::from_old` of it for a member the table does not list.
    pub saucer_look: SaucerLook,
    /// How the member's laser looks, the default for one that set none. A byte past the app's
    /// options draws as the first.
    pub laser: Laser,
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
    Multi,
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
    /// For my own entry that has a link: its link's id (`favorites::link_key`), which an entry of
    /// the library list (`EntryView.link_key`) shares once it is kept. Never the link itself.
    /// None for anything the user cannot keep: set by `commands::with_links`.
    pub keep_key: Option<crate::favorites::LinkKey>,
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

/// One seat on stage: its stream as the stage card draws it, and its shared level.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SeatView {
    #[serde(flatten)]
    pub playing: NowPlayingView,
    /// The seat's level in percent, 0 to 100, as everyone hears it. Always 100 outside Multi.
    pub level: u8,
    /// The member who set the level of another member's seat.
    pub set_by: Option<u8>,
    /// The viewer may take the seat off stage: its member or the host, in Multi.
    pub can_leave: bool,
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
    /// Only the host changes the mode. Always set on a host before `audiomosh/38`.
    pub mode_locked: bool,
    /// The member who last changed the mode, if the host said and it is still a member.
    pub mode_by: Option<u8>,
    /// The first seat. Outside Multi it is the one stream on stage.
    pub stage: Option<KeyView>,
    pub members: Vec<MemberView>,
    pub queue: Vec<QueueView>,
    /// The first seat's stream, for the parts of the page that show one stage.
    pub now_playing: Option<NowPlayingView>,
    /// Every seat on stage, in the order they took them. Empty when nothing is on stage.
    pub seats: Vec<SeatView>,
    /// When a seat plays my queued download, on any seat: its link's id (`favorites::link_key`),
    /// so the stage card's heart tells two links with one title apart. Never the link itself.
    pub stage_link: Option<crate::favorites::LinkKey>,
    /// The protocol this member's link to the host speaks, as its ALPN's number: 28 for
    /// `audiomosh/28`. The reaction picker dims what an older host cannot show.
    pub host_speaks: u16,
    /// `Some` exactly while the room's round robin plays turns (an `audiomosh/27` host).
    pub turns: Option<TurnsView>,
    /// In Queue mode, what takes the stage when the stream on it ends (`queue_next`).
    pub queue_next: Option<KeyView>,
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

fn playing_view(s: &RoomState, c: &StageControls) -> Option<NowPlayingView> {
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

fn seats(s: &RoomState, me: MemberIdx, host_speaks: Version) -> Vec<SeatView> {
    stage_controls(s, me)
        .into_iter()
        .map(|c| c.under(host_speaks))
        .filter_map(|c| {
            let seat = s.seat(c.key)?;
            Some(SeatView {
                playing: playing_view(s, &c)?,
                level: seat.level,
                set_by: seat.set_by.map(|m| m.0),
                can_leave: c.leave,
            })
        })
        .collect()
}

/// The room as the UI shows it. `looks` is the host's table of each member's look, temperament,
/// tint, laser, stage mark and saucer, and `host_speaks` is `Room::host_speaks`.
pub fn room_view(
    s: &RoomState,
    me: MemberIdx,
    looks: &LooksTable,
    host_speaks: Version,
) -> RoomView {
    let seats = seats(s, me, host_speaks);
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
            Mode::Multi => ModeView::Multi,
        },
        mode_locked: s.mode_locked,
        mode_by: s.mode_by.map(|m| m.0),
        stage: s.first_seat().map(Into::into),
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
                look: mosh_core::looks::alien(looks.get(idx), m.avatar),
                loves_current: m.loves_current,
                verified: m.verified,
                temperament: looks.get(idx).map(Looks::temperament),
                tint: looks.get(idx).map(Looks::tint).unwrap_or_default(),
                stage_mark: looks.get(idx).map(Looks::stage_mark).unwrap_or_default(),
                saucer: looks
                    .get(idx)
                    .map(|l| l.saucer(&m.avatar))
                    .unwrap_or_else(|| Saucer::from_alien(&m.avatar)),
                saucer_look: looks.get(idx).map_or_else(
                    || SaucerLook::from_old(Saucer::from_alien(&m.avatar)),
                    |l| l.saucer_look(&m.avatar),
                ),
                laser: looks.get(idx).map(Looks::laser).unwrap_or_default(),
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
        now_playing: seats.first().map(|seat| seat.playing.clone()),
        seats,
        stage_link: None,
        host_speaks: host_speaks.number(),
        turns: s
            .turns
            .as_ref()
            .map(|t| turns_view(s, t, mosh_engine::turns_clock_ms())),
        queue_next: queue_next(s).map(Into::into),
    }
}

/// The mode a host starts its rooms in, as `settings.json` keeps it. Persisted formats only add
/// fields, so it never gains Multi: a 0.4.0 build could not read that value. [`RoomMode`] names
/// the modes a host can switch to.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ModeName {
    Open,
    Elected,
    RoundRobin,
    Queue,
}

/// A mode the UI asks the host to switch to: `setMode`'s `mode`.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RoomMode {
    Open,
    Elected,
    RoundRobin,
    Queue,
    Multi,
}

impl RoomMode {
    /// The mode as an intent's `SetMode`. Round robin has none: the app enters it through
    /// `setTurns`, with a rule.
    pub fn kind(self) -> Result<ModeKind, String> {
        Ok(match self {
            RoomMode::Open => ModeKind::Open,
            RoomMode::Elected => ModeKind::Elected,
            RoomMode::Queue => ModeKind::Queue,
            RoomMode::Multi => ModeKind::Multi,
            RoomMode::RoundRobin => return Err("Round robin starts with a rule.".into()),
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

/// Why the room did not go to a member, in words for the UI. `name` is the member's name before
/// the call. `away` says, after the call, whether the member is away, or is `None` once it left.
pub fn transfer_text(e: &TransferError, name: Option<&str>, away: Option<bool>) -> String {
    let who = name.map_or_else(
        || "That member".to_owned(),
        |n| format!("\u{2068}{n}\u{2069}"),
    );
    match (e, away) {
        (TransferError::Refused(Reject::BadHeir), None) => "That member has left the room.".into(),
        (TransferError::Refused(Reject::BadHeir), Some(true)) => {
            format!("{who} is not connected right now. Try again when they are back.")
        }
        (TransferError::Refused(r), _) => reject_text(r),
        (TransferError::NotTaken, _) => {
            format!("{who} did not take the room. You are still the host.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transfer_says_why_the_member_did_not_get_the_room() {
        let bad = TransferError::Refused(Reject::BadHeir);
        assert_eq!(
            transfer_text(&bad, None, None),
            "That member has left the room."
        );
        assert_eq!(
            transfer_text(&bad, Some("Bo"), Some(true)),
            "\u{2068}Bo\u{2069} is not connected right now. Try again when they are back."
        );
        assert_eq!(
            transfer_text(&TransferError::NotTaken, Some("Bo"), None),
            "\u{2068}Bo\u{2069} did not take the room. You are still the host."
        );
        assert_eq!(
            transfer_text(&TransferError::NotTaken, None, Some(true)),
            "That member did not take the room. You are still the host."
        );
    }
    use mosh_core::ids::PeerAddr;
    use mosh_core::room::{Effects, Intent, Repeat, SourceInfo, apply, join};

    #[test]
    fn each_member_wears_its_mark_from_the_table_or_the_ring() {
        let mut s = RoomState::default();
        let ids: Vec<MemberIdx> = (0..3u8)
            .map(|i| {
                join(
                    &mut s,
                    PeerId([i; 32]),
                    format!("m{i}").as_str().into(),
                    PeerAddr::default(),
                )
                .unwrap()
            })
            .collect();
        let hat = Looks::new(
            StageMark::PartyHat,
            None,
            Temperament::default(),
            Tint::default(),
            Laser::default(),
        );
        let looks: LooksTable = [
            (ids[0], hat),
            // A newer build's mark.
            (ids[2], Looks::from_bytes(vec![99, 1]).unwrap()),
        ]
        .into();
        let v = serde_json::to_value(room_view(&s, ids[1], &looks, Version::NEWEST)).unwrap();
        let marks: Vec<&str> = (0..3)
            .map(|i| v["members"][i]["stageMark"].as_str().unwrap())
            .collect();
        assert_eq!(marks, ["partyHat", "ring", "ring"]);
        let plain =
            serde_json::to_value(room_view(&s, ids[1], &LooksTable::new(), Version::NEWEST))
                .unwrap();
        assert_eq!(plain["members"][0]["stageMark"], "ring");
    }

    /// A member's saucer is whole in every case: sent, partly sent, none sent, or no looks at all.
    #[test]
    fn each_member_flies_its_saucer_or_its_aliens() {
        use mosh_core::avatar::{Head, Skin};
        use mosh_core::saucer::{Dome, Hull, Lights, Paint, Trim};
        let mut s = RoomState::default();
        let ids: Vec<MemberIdx> = (0..4u8)
            .map(|i| {
                join(
                    &mut s,
                    PeerId([i; 32]),
                    format!("m{i}").as_str().into(),
                    PeerAddr::default(),
                )
                .unwrap()
            })
            .collect();
        for (i, id) in ids.iter().enumerate() {
            let m = s.members.get_mut(id).unwrap();
            m.avatar = Avatar {
                head: Head::ALL[i],
                skin: Skin::ALL[i * 2],
                ..Avatar::default()
            };
        }
        let picked = Saucer {
            hull: Hull::Pod,
            paint: Paint::Cherry,
            lights: Lights::White,
            dome: Dome::Violet,
            trim: Trim::Checks,
        };
        let temper = (Temperament::default(), Tint::default());
        // Only the hull and the paint are sent: the rest are the alien's.
        let mut part = vec![mosh_core::looks::UNSET; 6];
        part[1] = Hull::Flat.to_byte();
        part[2] = Paint::Mint.to_byte();
        let looks: LooksTable = [
            (
                ids[0],
                Looks::new(
                    StageMark::Ring,
                    Some(picked),
                    temper.0,
                    temper.1,
                    Laser::default(),
                ),
            ),
            (ids[1], Looks::from_bytes(part).unwrap()),
            (
                ids[2],
                Looks::new(StageMark::Ring, None, temper.0, temper.1, Laser::default()),
            ),
        ]
        .into();
        let v = serde_json::to_value(room_view(&s, ids[0], &looks, Version::NEWEST)).unwrap();
        let saucer = |i: usize| v["members"][i]["saucer"].clone();
        let alien = |i: usize| s.members[&ids[i]].avatar;
        assert_eq!(
            saucer(0),
            serde_json::json!({
                "hull": "pod", "paint": "cherry", "lights": "white", "dome": "violet",
                "trim": "checks",
            })
        );
        let mut mixed = Saucer::from_alien(&alien(1));
        mixed.hull = Hull::Flat;
        mixed.paint = Paint::Mint;
        assert_eq!(saucer(1), serde_json::to_value(mixed).unwrap());
        // No saucer sent, and a member the table does not list: the alien's.
        for i in [2, 3] {
            assert_eq!(
                saucer(i),
                serde_json::to_value(Saucer::from_alien(&alien(i))).unwrap(),
                "member {i}"
            );
        }
        assert_ne!(saucer(2), saucer(3));
    }

    /// The saucer look is the looks' own, read over the #153 saucer, or that saucer's `from_old`
    /// for a member with no looks or no saucer look.
    #[test]
    fn each_member_flies_its_saucer_look_or_its_saucers() {
        let mut s = RoomState::default();
        let ids: Vec<MemberIdx> = (0..3u8)
            .map(|i| {
                join(
                    &mut s,
                    PeerId([i; 32]),
                    format!("m{i}").as_str().into(),
                    PeerAddr::default(),
                )
                .unwrap()
            })
            .collect();
        let sent = SaucerLook::strict(&[9, 5, 3, 4, 6, 5, 6, 100, 204, 195, 150, 200, 33]).unwrap();
        let plain = Looks::new(
            StageMark::Ring,
            None,
            Temperament::default(),
            Tint::default(),
            Laser::default(),
        );
        let looks: LooksTable = [
            (ids[0], plain.clone().with_saucer_look(&sent)),
            (ids[1], plain),
        ]
        .into();
        let v = serde_json::to_value(room_view(&s, ids[0], &looks, Version::NEWEST)).unwrap();
        assert_eq!(
            v["members"][0]["saucerLook"],
            serde_json::json!([9, 5, 3, 4, 6, 5, 6, 100, 204, 195, 150, 200, 33])
        );
        for i in [1, 2] {
            let avatar = s.members[&ids[i]].avatar;
            assert_eq!(
                v["members"][i]["saucerLook"],
                serde_json::to_value(SaucerLook::from_old(Saucer::from_alien(&avatar))).unwrap(),
                "member {i}"
            );
            assert_eq!(v["members"][i]["saucerLook"].as_array().unwrap().len(), 13);
        }
    }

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
        // A guest of a host on `audiomosh/23`: the page dims the reactions that came later.
        let v =
            serde_json::to_value(room_view(&s, guest, &LooksTable::new(), Version::V23)).unwrap();
        assert_eq!(v["hostSpeaks"], 23);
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
            room_view(&s, host, &LooksTable::new(), Version::NEWEST)
                .now_playing
                .unwrap()
                .role,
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
        let np = room_view(&s, host, &LooksTable::new(), Version::NEWEST)
            .now_playing
            .unwrap();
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
        let mine = room_view(&s, guest, &LooksTable::new(), Version::NEWEST)
            .now_playing
            .unwrap();
        assert!(mine.can.seek, "the owner moves its own track");
        assert_eq!(
            room_view(
                &RoomState::default(),
                host,
                &LooksTable::new(),
                Version::NEWEST
            )
            .now_playing,
            None
        );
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
        assert_eq!((s.first_seat(), s.fallback), (share, share));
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
        assert_eq!(s.first_seat(), share, "the share keeps the stage");
        for me in [host, guest] {
            let np = room_view(&s, me, &LooksTable::new(), Version::NEWEST)
                .now_playing
                .unwrap();
            assert_eq!((np.kind, np.entry), (StageKindView::Live, None));
            assert_eq!(np.effects, Effects::NONE.into());
            assert!(!np.can.effects);
        }
        let v =
            serde_json::to_value(room_view(&s, host, &LooksTable::new(), Version::NEWEST)).unwrap();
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
        let v = serde_json::to_value(room_view(&s, other, &LooksTable::new(), Version::NEWEST))
            .unwrap();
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
            assert!(
                room_view(&s, who, &LooksTable::new(), Version::NEWEST)
                    .now_playing
                    .unwrap()
                    .can
                    .repeat
            );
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
        let v = serde_json::to_value(room_view(&s, other, &LooksTable::new(), Version::NEWEST))
            .unwrap();
        let shown = serde_json::json!({"speed": 85, "pitch": null, "bassDb": 0, "reverb": 40});
        assert_eq!(v["queue"][0]["effects"], shown);
        assert_eq!(v["nowPlaying"]["effects"], shown);
        assert_eq!(
            v["nowPlaying"]["can"]["effects"], true,
            "every member changes what plays now"
        );
        for who in [host, guest, other] {
            assert!(
                room_view(&s, who, &LooksTable::new(), Version::NEWEST)
                    .now_playing
                    .unwrap()
                    .can
                    .effects
            );
        }
        let back: EffectsView = serde_json::from_value(shown).unwrap();
        assert_eq!(Effects::from(back), slowed);
    }

    #[test]
    fn an_older_host_offers_a_guest_no_effects_on_the_track_that_plays() {
        let mut s = RoomState::default();
        let host = join(&mut s, PeerId([0; 32]), "host".into(), PeerAddr::default()).unwrap();
        let owner = join(&mut s, PeerId([1; 32]), "owner".into(), PeerAddr::default()).unwrap();
        let guest = join(&mut s, PeerId([2; 32]), "guest".into(), PeerAddr::default()).unwrap();
        apply(&mut s, host, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        let queued = Intent::Enqueue {
            title: "song".into(),
            duration_ms: Some(40_000),
        };
        apply(&mut s, owner, queued, 0).unwrap();
        let info = SourceInfo {
            label: "song".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        };
        apply(&mut s, owner, Intent::Publish(SourceId::QUEUE, info), 0).unwrap();
        let can = |who, host_speaks| {
            let v = room_view(&s, who, &LooksTable::new(), host_speaks);
            (
                v.now_playing.unwrap().can.effects,
                v.seats[0].playing.can.effects,
            )
        };
        for older in [Version::V20, Version::V29] {
            assert_eq!(can(owner, older), (true, true), "{older:?}: the owner");
            assert_eq!(can(host, older), (true, true), "{older:?}: the host");
            assert_eq!(can(guest, older), (false, false), "{older:?}: a guest");
        }
        assert_eq!(can(guest, Version::V30), (true, true));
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
            let c = room_view(s, who, &LooksTable::new(), Version::NEWEST)
                .now_playing
                .unwrap()
                .can;
            (c.next, c.previous, c.play_pause)
        };
        assert_eq!(keys(&s, host), (true, false, true));
        assert_eq!(keys(&s, sharer), (true, false, true));
        assert_eq!(keys(&s, guest), (false, false, false));
        info.remote.guests = true;
        apply(&mut s, sharer, Intent::Publish(SourceId(0), info), 0).unwrap();
        assert_eq!(keys(&s, guest), (true, false, true));
        let v = serde_json::to_value(room_view(&s, guest, &LooksTable::new(), Version::NEWEST))
            .unwrap();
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
        assert_eq!(
            reject_text(&Reject::EntryPlaying(4)),
            "The song that plays stays where it is."
        );
        assert_eq!(
            reject_text(&Reject::ModeLocked),
            "The host locked the mode."
        );
        assert_eq!(
            reject_text(&Reject::ModeTooSoon),
            "The mode just changed. Try again in a few seconds."
        );
    }

    #[test]
    fn the_view_says_who_may_change_the_mode_and_who_did() {
        let mut s = RoomState::default();
        let host = join(&mut s, PeerId([1; 32]), "h".into(), PeerAddr::default()).unwrap();
        let guest = join(&mut s, PeerId([2; 32]), "g".into(), PeerAddr::default()).unwrap();
        let view = |s: &RoomState| {
            let v = room_view(s, guest, &LooksTable::new(), Version::NEWEST);
            let v = serde_json::to_value(v).unwrap();
            (v["modeLocked"].clone(), v["modeBy"].clone())
        };
        assert_eq!(view(&s), (false.into(), serde_json::Value::Null));
        apply(&mut s, guest, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        apply(&mut s, host, Intent::SetModeLock(true), 0).unwrap();
        assert_eq!(view(&s), (true.into(), guest.0.into()));
    }

    #[test]
    fn a_mode_without_turns_has_none() {
        let mut s = RoomState::default();
        join(&mut s, PeerId([9; 32]), "h".into(), PeerAddr::default()).unwrap();
        assert_eq!(
            room_view(&s, MemberIdx(0), &LooksTable::new(), Version::NEWEST).turns,
            None
        );
        let v = serde_json::to_value(room_view(
            &s,
            MemberIdx(0),
            &LooksTable::new(),
            Version::NEWEST,
        ))
        .unwrap();
        assert_eq!(v["turns"], serde_json::Value::Null);
    }

    #[test]
    fn the_host_is_whoever_the_state_names() {
        let mut s = RoomState::default();
        join(&mut s, PeerId([9; 32]), "h".into(), PeerAddr::default()).unwrap();
        let a = join(&mut s, PeerId([1; 32]), "a".into(), PeerAddr::default()).unwrap();
        let b = join(&mut s, PeerId([2; 32]), "b".into(), PeerAddr::default()).unwrap();
        mosh_core::room::move_host(&mut s, a).unwrap();
        let v = room_view(&s, b, &LooksTable::new(), Version::NEWEST);
        assert_eq!((v.host, v.next_host, v.term), (a.0, Some(b.0), 1));
        assert!(v.members.iter().all(|m| m.idx != 0), "the old host is gone");
    }

    #[test]
    fn each_member_wears_the_alien_its_looks_carry_or_else_its_avatar() {
        use mosh_core::avatar::{Avatar, Skin};
        use mosh_core::temper::{Temperament, Tint};
        let mut s = RoomState::default();
        let wears = join(&mut s, PeerId([1; 32]), "a".into(), PeerAddr::default()).unwrap();
        let no_alien = join(&mut s, PeerId([2; 32]), "b".into(), PeerAddr::default()).unwrap();
        let no_looks = join(&mut s, PeerId([3; 32]), "c".into(), PeerAddr::default()).unwrap();
        for m in [no_alien, no_looks] {
            s.members.get_mut(&m).unwrap().avatar.skin = Skin::Orchid;
        }
        let mut bytes = Look::from_old(Avatar::default()).bytes();
        bytes[0] = 9;
        bytes[11] = 109;
        let worn = Look::strict(&bytes).unwrap();
        let plain = Looks::new(
            StageMark::default(),
            None,
            Temperament::default(),
            Tint::default(),
            Laser::default(),
        );
        let table = LooksTable::from([(wears, plain.clone().with_alien(&worn)), (no_alien, plain)]);
        let v = room_view(&s, wears, &table, Version::NEWEST);
        let look = |i: MemberIdx| v.members.iter().find(|m| m.idx == i.0).unwrap().look;
        assert_eq!(look(wears), worn);
        for m in [no_alien, no_looks] {
            assert_eq!(look(m), Look::from_old(s.members[&m].avatar));
        }
        assert_ne!(look(no_alien), Look::from_old(Avatar::default()));
    }

    #[test]
    fn round_robin_has_no_mode_intent() {
        assert!(RoomMode::RoundRobin.kind().is_err());
        assert_eq!(RoomMode::Queue.kind(), Ok(ModeKind::Queue));
        assert_eq!(RoomMode::Multi.kind(), Ok(ModeKind::Multi));
    }

    #[test]
    fn multi_shows_a_seat_per_stream_with_its_level_who_set_it_and_who_may_take_it_off() {
        let mut s = RoomState::default();
        let host = join(&mut s, PeerId([9; 32]), "host".into(), PeerAddr::default()).unwrap();
        let ada = join(&mut s, PeerId([1; 32]), "ada".into(), PeerAddr::default()).unwrap();
        let bo = join(&mut s, PeerId([2; 32]), "bo".into(), PeerAddr::default()).unwrap();
        apply(&mut s, host, Intent::SetMode(ModeKind::Multi), 0).unwrap();
        let info = SourceInfo {
            label: "tone".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        for who in [ada, bo] {
            apply(&mut s, who, Intent::Publish(SourceId(0), info.clone()), 0).unwrap();
        }
        let key = |member| StreamKey {
            member,
            source: SourceId(0),
        };
        apply(
            &mut s,
            ada,
            Intent::SetSeatLevel {
                key: key(bo),
                level: 40,
            },
            0,
        )
        .unwrap();
        let v = room_view(&s, ada, &LooksTable::new(), Version::NEWEST);
        assert_eq!(v.mode, ModeView::Multi);
        let seats: Vec<_> = v
            .seats
            .iter()
            .map(|x| (x.playing.key, x.level, x.set_by, x.can_leave))
            .collect();
        assert_eq!(
            seats,
            vec![
                (key(ada).into(), 100, None, true),
                (key(bo).into(), 40, Some(ada.0), false),
            ],
            "a guest set another guest's level, and may not take that seat off"
        );
        assert_eq!(v.stage, Some(key(ada).into()), "the first seat");
        assert_eq!(v.now_playing.as_ref(), Some(&v.seats[0].playing));
        let host_sees = room_view(&s, host, &LooksTable::new(), Version::NEWEST);
        assert!(host_sees.seats.iter().all(|x| x.can_leave));
        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(json["seats"][1]["setBy"], ada.0);
        assert_eq!(json["seats"][1]["level"], 40);
        assert_eq!(json["seats"][1]["canLeave"], false);
        assert_eq!(
            json["seats"][1]["kind"], "live",
            "the stream's fields are flat"
        );
        assert!(
            room_view(
                &RoomState::default(),
                host,
                &LooksTable::new(),
                Version::NEWEST
            )
            .seats
            .is_empty()
        );
    }

    #[test]
    fn outside_multi_the_one_seat_is_full_and_has_no_seat_controls() {
        let mut s = RoomState::default();
        let host = join(&mut s, PeerId([9; 32]), "host".into(), PeerAddr::default()).unwrap();
        let info = SourceInfo {
            label: "tone".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        apply(&mut s, host, Intent::Publish(SourceId(0), info), 0).unwrap();
        let v = room_view(&s, host, &LooksTable::new(), Version::NEWEST);
        assert_eq!(v.seats.len(), 1);
        let seat = &v.seats[0];
        assert_eq!(
            (seat.level, seat.set_by, seat.can_leave),
            (100, None, false)
        );
    }
}
