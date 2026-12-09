//! What the room did, as one alien sees it. [`Scene`] compares each look at the room with the last
//! and names the change worth a quip, or the time that passed without one. Every cue comes from
//! what a member already holds: the room's state, the songs its shares show, its own clock and
//! the hour on it, which the caller reads.

use std::collections::BTreeMap;
use std::mem::{Discriminant, discriminant};

use super::Cue;
use super::ear::{Ear, Heard};
use crate::controls::{StageKind, stage_controls};
use crate::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use crate::playing::Shown;
use crate::room::{Effects, Mode, QueueEntry, Repeat, RoomState};

/// An alien greets a member this long after it joins, so the newcomer's screen, which starts
/// listening once it is in, sees the welcome.
pub const GREET_AFTER_MS: u64 = 3_000;
/// A song this long gets a word about its length.
pub const LONG_SONG_MS: u64 = 7 * 60_000;
/// Music plays and nobody says a thing for this long: a lull.
pub const LULL_MS: u64 = 15 * 60_000;
/// The stage stays empty this long.
pub const LONG_EMPTY_MS: u64 = 5 * 60_000;
/// A queued track that ends this long before its length was skipped.
pub const SKIP_EARLY_MS: u64 = 15_000;
/// A share's song that changes this soon after it started was skipped.
pub const SKIP_LIVE_MS: u64 = 20_000;
/// How many songs of shares an alien remembers, to know one that comes back.
const SONGS_KEPT: usize = 32;

/// Late at night by the member's clock: from 23:00 to 04:59.
pub fn is_late(hour: u8) -> bool {
    !(5..23).contains(&hour)
}

/// What the room plays, as a quip about the music sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OnAir {
    /// Nothing on stage.
    #[default]
    Nothing,
    /// A queue entry, and which of its plays: a repeat is a new song.
    Entry { id: u32, play: u32 },
    /// A queue entry that waits for its away owner to publish the queue source, and may never
    /// play: no song, but the same one again if its owner is back in time.
    Away { id: u32, play: u32 },
    /// A live share, and the title and artist of the song it shows, if it shows one.
    Live {
        key: StreamKey,
        song: Option<(String, String)>,
    },
}

impl OnAir {
    /// What member `me` sees on stage in `state`, with the songs the room's shares show: the seat
    /// `me` holds, or the first seat when it holds none. A track that plays as soon as its owner
    /// publishes the queue source is the song already, so a hand-off between two owners' tracks
    /// is a new song, not an empty stage. A track that waits for an away owner to publish is
    /// [`OnAir::Away`] until its owner is back. An owner who drops mid-song keeps its queue
    /// published, and its track stays the song.
    pub fn of(state: &RoomState, me: MemberIdx, shown: &Shown) -> OnAir {
        let waiting = |e: &QueueEntry| match state.members.get(&e.owner) {
            Some(m) if m.is_away() => OnAir::Away {
                id: e.id,
                play: e.played,
            },
            Some(_) => OnAir::Entry {
                id: e.id,
                play: e.played,
            },
            None => OnAir::Nothing,
        };
        if !state.members.contains_key(&me) {
            return OnAir::Nothing;
        }
        let seat = state.seat_of(me).or(state.stage.first());
        // Queue mode leaves the stage empty until the head's owner publishes the queue source.
        let Some(key) = seat.map(|s| s.key) else {
            return state
                .playing_tracks()
                .next()
                .map_or(OnAir::Nothing, waiting);
        };
        let Some(c) = stage_controls(state, me).into_iter().find(|c| c.key == key) else {
            let pending = (key.source == SourceId::QUEUE)
                .then(|| state.playing_track(key.member))
                .flatten();
            return pending.map_or(OnAir::Nothing, waiting);
        };
        match (c.kind, c.entry) {
            (StageKind::Queued, Some(id)) => {
                let play = state
                    .queue
                    .iter()
                    .find(|e| e.id == id)
                    .map_or(0, |e| e.played);
                OnAir::Entry { id, play }
            }
            _ => OnAir::Live {
                key: c.key,
                song: shown
                    .get(&c.key)
                    .map(|p| (p.title.clone(), p.artist.clone())),
            },
        }
    }

    /// What going from `self` to `next` gives an alien to say: a new song, a new share on stage,
    /// or an empty stage. `self` is what [`OnAir::then`] kept. A share that stops showing its song
    /// has not changed songs, and nor has one that shows its first song: taking the stage cued.
    pub fn cue(&self, next: &OnAir) -> Option<Cue> {
        match (self, next) {
            (a, b) if a == b || a.waits_as(b) => None,
            (a, b) if !a.on_stage() && !b.on_stage() => None,
            (_, b) if !b.on_stage() => Some(Cue::StageEmpty),
            (OnAir::Live { key: a, song: s }, OnAir::Live { key: b, song: t })
                if a == b && (s.is_none() || t.is_none()) =>
            {
                None
            }
            _ => Some(Cue::SongChange),
        }
    }

    /// What the next [`OnAir::cue`] compares with after `next`: `next`, except that a share which
    /// stops showing its song keeps the last one it showed, so showing it again is no new song,
    /// and a track whose owner goes away before it plays stays the song it was.
    pub fn then(self, next: OnAir) -> OnAir {
        if self.waits_as(&next) {
            return self;
        }
        match (&self, &next) {
            (
                OnAir::Live {
                    key: a,
                    song: Some(_),
                },
                OnAir::Live { key: b, song: None },
            ) if a == b => self,
            _ => next,
        }
    }

    /// Something is on stage: a track or a share, not an empty stage or a track that waits for
    /// its away owner.
    fn on_stage(&self) -> bool {
        !matches!(self, OnAir::Nothing | OnAir::Away { .. })
    }

    /// `next` is this track, waiting for its owner who went away.
    fn waits_as(&self, next: &OnAir) -> bool {
        matches!(
            (self, next),
            (OnAir::Entry { id: a, play: p }, OnAir::Away { id: b, play: q }) if (a, p) == (b, q)
        )
    }
}

/// A queued track on air, as the last look saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Track {
    id: u32,
    play: u32,
    effects: Effects,
    repeat: Repeat,
    /// How long it plays at its speed, when its length is known.
    plays_ms: Option<u64>,
}

impl Track {
    fn of(state: &RoomState, on_air: &OnAir) -> Option<Track> {
        let OnAir::Entry { id, play } = *on_air else {
            return None;
        };
        let e = state.queue.iter().find(|e| e.id == id)?;
        Some(Track {
            id,
            play,
            effects: e.effects,
            repeat: e.repeat,
            plays_ms: e
                .duration_ms
                .map(|d| u64::from(d) * 100 / u64::from(e.effects.speed.max(1))),
        })
    }

    /// What changed in how the same play sounds, from `self` to `now`.
    fn change(self, now: Track) -> Option<Cue> {
        let (a, b) = (self.effects, now.effects);
        if b.speed > a.speed {
            Some(Cue::SpeedUp)
        } else if b.speed < a.speed {
            Some(Cue::SlowDown)
        } else if b.bass_db > a.bass_db {
            Some(Cue::Bass)
        } else if b.reverb > a.reverb {
            Some(Cue::Reverb)
        } else if b.pitch != a.pitch && b.pitch.is_some() {
            Some(Cue::Pitch)
        } else if self.repeat == Repeat::Off && now.repeat != Repeat::Off {
            Some(Cue::Looped)
        } else {
            None
        }
    }
}

/// What a song, or a spell of empty stage, already had its say about. Each comes once.
#[derive(Debug, Clone, Copy, Default)]
struct Done {
    long: bool,
    crowd: bool,
    loved: bool,
    paused: bool,
}

/// What one alien remembers of the room, to tell what changed. The app makes one when the alien
/// starts and shows it the room at every change, and every few seconds besides.
#[derive(Debug)]
pub struct Scene {
    /// What was on air, as [`OnAir::then`] keeps it.
    on_air: OnAir,
    /// The stream on stage.
    stage: Option<StreamKey>,
    /// The queued track on air.
    track: Option<Track>,
    /// The share's song on air shows paused.
    paused: bool,
    /// When the song on air started, or the stage emptied, or this alien started.
    since_ms: u64,
    /// This alien saw the song on air start.
    from_start: bool,
    /// A song was on air at some point for this alien.
    any_song: bool,
    /// Songs of shares, as title and artist, the latest last.
    songs: Vec<(String, String)>,
    members: BTreeMap<MemberIdx, PeerId>,
    /// When to greet the members who joined last, if they are still waiting for it.
    greet_ms: Option<u64>,
    term: u64,
    mode: Discriminant<Mode>,
    done: Done,
    /// What this alien heard of the song on air.
    ear: Ear,
    /// The sound cue the ear gave, waiting for the next look.
    heard: Option<Cue>,
    /// This night's late quip came.
    night: bool,
    /// When the room last showed a bubble.
    bubble_ms: u64,
    /// The lull since then had its quip.
    lull: bool,
}

impl Scene {
    /// What member `me` sees at `now_ms`, when its alien starts.
    pub fn new(state: &RoomState, me: MemberIdx, shown: &Shown, now_ms: u64) -> Scene {
        let on_air = OnAir::of(state, me, shown);
        let crowd = crowd(state);
        let mut scene = Scene {
            stage: state.first_seat(),
            track: Track::of(state, &on_air),
            paused: paused(&on_air, shown),
            since_ms: now_ms,
            from_start: false,
            any_song: on_air.on_stage(),
            songs: Vec::new(),
            members: members(state),
            greet_ms: None,
            term: state.term,
            mode: discriminant(&state.mode),
            done: Done {
                crowd,
                loved: loves(state, me),
                ..Done::default()
            },
            ear: Ear::default(),
            heard: None,
            night: false,
            bubble_ms: now_ms,
            lull: false,
            on_air,
        };
        scene.keep_song();
        scene
    }

    /// Notes that the room showed a bubble at `now_ms`, which ends a lull.
    pub fn heard(&mut self, now_ms: u64) {
        self.bubble_ms = now_ms;
        self.lull = false;
    }

    /// Hears the stage as `heard` at `now_ms`. The alien says what it heard at the next look, if
    /// the song stays. Nothing is heard while the stage is empty or the share's song shows paused.
    pub fn hear(&mut self, heard: Heard, now_ms: u64) {
        if !self.on_air.on_stage() || self.paused {
            return;
        }
        let cue = self.ear.hear(heard, now_ms);
        self.heard = self.heard.or(cue);
    }

    /// What member `me` sees of the room at `now_ms`, `hour` o'clock on its own clock, and the
    /// change worth a quip since the last look, if any: a new host, a member who left or a new
    /// mode first, then the stage and the song on it, then a welcome that is due, then time
    /// passing.
    pub fn look(
        &mut self,
        state: &RoomState,
        me: MemberIdx,
        shown: &Shown,
        now_ms: u64,
        hour: u8,
    ) -> Option<Cue> {
        if !is_late(hour) {
            self.night = false;
        }
        let room = self.room(state, me, now_ms);
        let stage = self.stage(state, me, shown, now_ms, hour);
        room.or(stage)
            .or_else(|| self.greet(now_ms))
            .or_else(|| self.time(state, now_ms))
    }

    /// A welcome to the members who joined, once it is due.
    fn greet(&mut self, now_ms: u64) -> Option<Cue> {
        let due = self.greet_ms.is_some_and(|t| now_ms >= t);
        if due {
            self.greet_ms = None;
        }
        due.then_some(Cue::Join)
    }

    fn room(&mut self, state: &RoomState, me: MemberIdx, now_ms: u64) -> Option<Cue> {
        let now = members(state);
        let joined = now
            .iter()
            .any(|(i, p)| *i != me && self.members.get(i) != Some(p));
        let left = self
            .members
            .iter()
            .any(|(i, p)| *i != me && now.get(i) != Some(p));
        let host = state.term != self.term;
        let mode = discriminant(&state.mode) != self.mode;
        self.members = now;
        self.term = state.term;
        self.mode = discriminant(&state.mode);
        if joined {
            self.greet_ms = Some(now_ms + GREET_AFTER_MS);
        }
        if host || left {
            // A host change or a leave says more than a welcome that waits.
            self.greet_ms = None;
        }
        if host {
            Some(Cue::HostChange)
        } else if left {
            Some(Cue::Leave)
        } else if mode {
            Some(Cue::ModeChange)
        } else {
            None
        }
    }

    fn stage(
        &mut self,
        state: &RoomState,
        me: MemberIdx,
        shown: &Shown,
        now_ms: u64,
        hour: u8,
    ) -> Option<Cue> {
        let next = OnAir::of(state, me, shown);
        let track = Track::of(state, &next);
        let paused = paused(&next, shown);
        let cue = match self.on_air.cue(&next) {
            Some(Cue::StageEmpty) => {
                self.since_ms = now_ms;
                self.done = Done::default();
                self.ear = Ear::default();
                self.heard = None;
                Some(if state.claimable {
                    Cue::StageFree
                } else {
                    Cue::StageEmpty
                })
            }
            Some(_) => {
                let cue = self.new_song(state, &next, now_ms, hour);
                self.since_ms = now_ms;
                self.from_start = true;
                self.any_song = true;
                self.done = Done::default();
                self.ear = Ear::default();
                self.heard = None;
                Some(cue)
            }
            None => self.same_song(state, me, &next, track, paused),
        };
        self.on_air = std::mem::take(&mut self.on_air).then(next);
        self.stage = state.first_seat();
        self.track = track;
        self.paused = paused;
        self.keep_song();
        cue
    }

    /// Which kind of new song `next` is, against what was on air.
    fn new_song(&mut self, state: &RoomState, next: &OnAir, now_ms: u64, hour: u8) -> Cue {
        let played = now_ms.saturating_sub(self.since_ms);
        let skipped = self.from_start
            && match (&self.on_air, self.track) {
                (OnAir::Entry { .. }, Some(t)) => {
                    t.plays_ms.is_some_and(|ms| played + SKIP_EARLY_MS < ms)
                }
                (
                    OnAir::Live {
                        key: a,
                        song: Some(_),
                    },
                    _,
                ) => {
                    played < SKIP_LIVE_MS
                        && matches!(next, OnAir::Live { key: b, song: Some(_) } if a == b)
                }
                _ => false,
            };
        let again = match next {
            OnAir::Entry { play, .. } => *play > 0,
            OnAir::Live { song: Some(s), .. } => self.songs.contains(s),
            _ => false,
        };
        let last = match next {
            OnAir::Entry { id, .. } => state.queue.iter().find(|e| e.id == *id).is_some_and(|e| {
                let line = match state.mode {
                    Mode::Queue => state.queue.len(),
                    _ => state.queue.iter().filter(|o| o.owner == e.owner).count(),
                };
                e.repeat == Repeat::Off && line == 1
            }),
            _ => false,
        };
        let moved = self.on_air.on_stage()
            && matches!((self.stage, state.first_seat()), (Some(a), Some(b)) if a.member != b.member);
        let handed = match state.mode {
            Mode::Open if moved => Some(Cue::Takeover),
            Mode::RoundRobin { .. } if moved => Some(Cue::NewTurn),
            Mode::Elected if self.stage.is_some() && self.stage != state.first_seat() => {
                Some(Cue::Voted)
            }
            _ => None,
        };
        if !self.any_song {
            Cue::FirstSong
        } else if skipped {
            Cue::Skip
        } else if again {
            Cue::Repeat
        } else if last {
            Cue::LastSong
        } else if let Some(cue) = handed {
            cue
        } else if is_late(hour) && !self.night {
            self.night = true;
            Cue::LateNight
        } else {
            Cue::SongChange
        }
    }

    /// What changed about the song that stays on air.
    fn same_song(
        &mut self,
        state: &RoomState,
        me: MemberIdx,
        next: &OnAir,
        track: Option<Track>,
        paused: bool,
    ) -> Option<Cue> {
        let crowd = crowd(state);
        let loved = loves(state, me);
        let sound = match (self.track, track) {
            (Some(a), Some(b)) if (a.id, a.play) == (b.id, b.play) => a.change(b),
            _ => None,
        };
        if paused && !self.paused && !self.done.paused {
            self.done.paused = true;
            Some(Cue::Paused)
        } else if sound.is_some() {
            sound
        } else if crowd && !self.done.crowd {
            self.done.crowd = true;
            Some(Cue::Crowd)
        } else if loved && !self.done.loved && next.on_stage() {
            self.done.loved = true;
            Some(Cue::Loved)
        } else {
            self.heard.take()
        }
    }

    /// What time passing gives to say, once per song, empty spell or lull.
    fn time(&mut self, state: &RoomState, now_ms: u64) -> Option<Cue> {
        let on = now_ms.saturating_sub(self.since_ms);
        let song = match &self.on_air {
            OnAir::Nothing | OnAir::Away { .. } => {
                if on >= LONG_EMPTY_MS && !self.done.long {
                    self.done.long = true;
                    return Some(Cue::LongEmpty);
                }
                return None;
            }
            OnAir::Entry { .. } | OnAir::Live { song: Some(_), .. } => true,
            OnAir::Live { song: None, .. } => false,
        };
        if song && on >= LONG_SONG_MS && !self.done.long {
            self.done.long = true;
            Some(Cue::LongSong)
        } else if state.members.len() > 1
            && now_ms.saturating_sub(self.bubble_ms) >= LULL_MS
            && !self.lull
        {
            self.lull = true;
            Some(Cue::Lull)
        } else {
            None
        }
    }

    /// Remembers the song of the share on air.
    fn keep_song(&mut self) {
        if let OnAir::Live { song: Some(s), .. } = &self.on_air
            && self.songs.last() != Some(s)
        {
            self.songs.retain(|k| k != s);
            if self.songs.len() == SONGS_KEPT {
                self.songs.remove(0);
            }
            self.songs.push(s.clone());
        }
    }
}

fn members(state: &RoomState) -> BTreeMap<MemberIdx, PeerId> {
    state.members.iter().map(|(i, m)| (*i, m.peer)).collect()
}

/// More than half the room, and at least two, love the song on stage.
fn crowd(state: &RoomState) -> bool {
    let fans = state.members.values().filter(|m| m.loves_current).count();
    fans >= 2 && 2 * fans > state.members.len()
}

fn loves(state: &RoomState, me: MemberIdx) -> bool {
    state.members.get(&me).is_some_and(|m| m.loves_current)
}

/// The share's song on air shows paused.
fn paused(on_air: &OnAir, shown: &Shown) -> bool {
    match on_air {
        OnAir::Live { key, song: Some(_) } => shown.get(key).is_some_and(|p| p.paused),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod on_air {
        use std::sync::Arc;

        use super::*;
        use crate::ids::{PeerAddr, SourceId};
        use crate::playing::Playing;
        use crate::room::{Intent, ModeKind, SourceInfo, SourceKind, apply, away, join, tick};

        fn go(s: &mut RoomState, who: u8, intent: Intent) {
            apply(s, MemberIdx(who), intent, 0).unwrap();
        }

        fn publish(s: &mut RoomState, who: u8, src: u8) {
            let info = SourceInfo {
                label: "x".into(),
                kind: SourceKind::Apps,
                remote: Default::default(),
            };
            go(s, who, Intent::Publish(SourceId(src), info));
        }

        fn room() -> RoomState {
            let mut s = RoomState::default();
            for i in 0..2 {
                let name = format!("m{i}").into();
                join(&mut s, PeerId([i; 32]), name, PeerAddr::default()).unwrap();
            }
            s
        }

        fn song(title: &str) -> Arc<Playing> {
            Arc::new(Playing {
                title: title.into(),
                artist: "band".into(),
                art: None,
                paused: false,
            })
        }

        /// The cues a member sees, one per step, keeping what the driver keeps.
        fn cues(steps: &[OnAir]) -> Vec<Option<Cue>> {
            let mut kept = steps[0].clone();
            steps[1..]
                .iter()
                .map(|next| {
                    let cue = kept.cue(next);
                    kept = kept.clone().then(next.clone());
                    cue
                })
                .collect()
        }

        #[test]
        fn a_new_song_a_new_share_and_an_empty_stage_are_cues() {
            let mut s = room();
            let me = MemberIdx(1);
            let mut shown = Shown::new();
            let mut steps = vec![OnAir::of(&s, me, &shown)];
            publish(&mut s, 0, 0);
            let key = s.first_seat().unwrap();
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("one"));
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("one"));
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("two"));
            steps.push(OnAir::of(&s, me, &shown));
            shown.remove(&key);
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("two"));
            steps.push(OnAir::of(&s, me, &shown));
            shown.remove(&key);
            steps.push(OnAir::of(&s, me, &shown));
            shown.insert(key, song("three"));
            steps.push(OnAir::of(&s, me, &shown));
            go(&mut s, 0, Intent::Unpublish(SourceId(0)));
            steps.push(OnAir::of(&s, me, &shown));
            assert_eq!(
                cues(&steps),
                [
                    Some(Cue::SongChange), // a share took the stage
                    None,                  // it showed its first song: one cue per share
                    None,                  // the same song again
                    Some(Cue::SongChange), // the next song
                    None,                  // it stopped showing it
                    None,                  // and showed the same one again
                    None,                  // a blank between songs
                    Some(Cue::SongChange), // then a new one
                    Some(Cue::StageEmpty),
                ]
            );
        }

        #[test]
        fn each_queued_play_is_a_new_song() {
            let mut s = room();
            let me = MemberIdx(0);
            let shown = Shown::new();
            go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
            let enqueue = Intent::Enqueue {
                title: "song".into(),
                duration_ms: Some(1000),
            };
            let mut steps = vec![OnAir::of(&s, me, &shown)];
            go(&mut s, 1, enqueue.clone());
            go(&mut s, 1, enqueue);
            steps.push(OnAir::of(&s, me, &shown));
            publish(&mut s, 1, SourceId::QUEUE.0);
            steps.push(OnAir::of(&s, me, &shown));
            let (id, play) = (s.queue[0].id, s.queue[0].played);
            go(&mut s, 1, Intent::TrackEnded { id, play });
            steps.push(OnAir::of(&s, me, &shown));
            assert_eq!(
                cues(&steps),
                [
                    Some(Cue::SongChange), // the first track plays once its owner publishes
                    None,                  // its owner published it
                    Some(Cue::SongChange), // the next track
                ]
            );
            assert!(matches!(steps[3], OnAir::Entry { id: next, .. } if next != id));
        }

        #[test]
        fn in_queue_mode_a_hand_off_between_owners_is_a_new_song_not_an_empty_stage() {
            let mut s = room();
            let me = MemberIdx(0);
            let shown = Shown::new();
            go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
            let enqueue = Intent::Enqueue {
                title: "song".into(),
                duration_ms: Some(1000),
            };
            go(&mut s, 1, enqueue.clone());
            go(&mut s, 0, enqueue);
            publish(&mut s, 1, SourceId::QUEUE.0);
            let mut steps = vec![OnAir::of(&s, me, &shown)];
            let end = |s: &mut RoomState, who: u8| {
                let (id, play) = (s.queue[0].id, s.queue[0].played);
                go(s, who, Intent::TrackEnded { id, play });
            };
            end(&mut s, 1);
            // The stage stays empty until the next owner publishes the queue source.
            assert_eq!(s.first_seat(), None);
            steps.push(OnAir::of(&s, me, &shown));
            publish(&mut s, 0, SourceId::QUEUE.0);
            steps.push(OnAir::of(&s, me, &shown));
            end(&mut s, 0);
            steps.push(OnAir::of(&s, me, &shown));
            assert_eq!(
                cues(&steps),
                [
                    Some(Cue::SongChange), // the next owner's track, before its publish
                    None,                  // its owner published it
                    Some(Cue::StageEmpty), // the queue ran out
                ]
            );
        }

        #[test]
        fn in_queue_mode_a_head_whose_owner_is_away_is_no_song_until_its_owner_is_back() {
            for back in [true, false] {
                let mut s = room();
                let me = MemberIdx(0);
                let shown = Shown::new();
                go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
                let enqueue = Intent::Enqueue {
                    title: "song".into(),
                    duration_ms: Some(1000),
                };
                go(&mut s, 0, enqueue.clone());
                go(&mut s, 1, enqueue);
                publish(&mut s, 0, SourceId::QUEUE.0);
                let mut steps = vec![OnAir::of(&s, me, &shown)];
                away(&mut s, MemberIdx(1), 20_000);
                let (id, play) = (s.queue[0].id, s.queue[0].played);
                go(&mut s, 0, Intent::TrackEnded { id, play });
                steps.push(OnAir::of(&s, me, &shown));
                if back {
                    join(&mut s, PeerId([1; 32]), "m1".into(), PeerAddr::default()).unwrap();
                } else {
                    tick(&mut s, 20_000);
                }
                steps.push(OnAir::of(&s, me, &shown));
                let after = if back {
                    Some(Cue::SongChange) // its owner is back, so the track plays at its publish
                } else {
                    None // the host dropped its owner, and the track with it
                };
                assert_eq!(cues(&steps), [Some(Cue::StageEmpty), after], "back: {back}");
            }
        }

        /// The next head's owner is here at the hand-off, then drops before its queue task
        /// publishes. Its track waits, and is the same song if its owner is back in time.
        #[test]
        fn a_head_whose_owner_drops_before_it_plays_is_one_song_if_its_owner_is_back() {
            for back in [true, false] {
                let mut s = room();
                let me = MemberIdx(0);
                let shown = Shown::new();
                go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
                let enqueue = Intent::Enqueue {
                    title: "song".into(),
                    duration_ms: Some(1000),
                };
                go(&mut s, 0, enqueue.clone());
                go(&mut s, 1, enqueue);
                publish(&mut s, 0, SourceId::QUEUE.0);
                let mut steps = vec![OnAir::of(&s, me, &shown)];
                let (id, play) = (s.queue[0].id, s.queue[0].played);
                go(&mut s, 0, Intent::TrackEnded { id, play });
                steps.push(OnAir::of(&s, me, &shown));
                away(&mut s, MemberIdx(1), 20_000);
                let head = s.queue[0].id;
                assert_eq!(OnAir::of(&s, me, &shown), OnAir::Away { id: head, play: 0 });
                steps.push(OnAir::of(&s, me, &shown));
                if back {
                    join(&mut s, PeerId([1; 32]), "m1".into(), PeerAddr::default()).unwrap();
                } else {
                    tick(&mut s, 20_000);
                }
                steps.push(OnAir::of(&s, me, &shown));
                let after = if back {
                    None // the same track, which plays at its publish
                } else {
                    Some(Cue::StageEmpty) // the host dropped its owner, and the track with it
                };
                assert_eq!(
                    cues(&steps),
                    [Some(Cue::SongChange), None, after],
                    "back: {back}"
                );
            }
        }

        /// In Open and in Multi a member's queue takes a seat before its owner publishes it. An
        /// owner who drops then leaves a track that waits for it: no song, as in Queue mode.
        #[test]
        fn a_seated_queue_whose_owner_drops_before_it_plays_waits_for_its_owner() {
            for mode in [ModeKind::Open, ModeKind::Multi] {
                for back in [true, false] {
                    let mut s = room();
                    let me = MemberIdx(0);
                    let shown = Shown::new();
                    go(&mut s, 0, Intent::SetMode(mode));
                    go(
                        &mut s,
                        1,
                        Intent::Enqueue {
                            title: "song".into(),
                            duration_ms: Some(1000),
                        },
                    );
                    let mut steps = vec![OnAir::of(&s, me, &shown)];
                    let queue = StreamKey {
                        member: MemberIdx(1),
                        source: SourceId::QUEUE,
                    };
                    go(&mut s, 1, Intent::TakeStage(queue));
                    assert_eq!(s.first_seat(), Some(queue), "{mode:?}");
                    steps.push(OnAir::of(&s, me, &shown));
                    away(&mut s, MemberIdx(1), 20_000);
                    let id = s.queue[0].id;
                    assert_eq!(
                        OnAir::of(&s, me, &shown),
                        OnAir::Away { id, play: 0 },
                        "{mode:?}"
                    );
                    steps.push(OnAir::of(&s, me, &shown));
                    if back {
                        join(&mut s, PeerId([1; 32]), "m1".into(), PeerAddr::default()).unwrap();
                    } else {
                        tick(&mut s, 20_000);
                    }
                    steps.push(OnAir::of(&s, me, &shown));
                    let after = if back { None } else { Some(Cue::StageEmpty) };
                    assert_eq!(
                        cues(&steps),
                        [Some(Cue::SongChange), None, after],
                        "{mode:?}, back: {back}"
                    );
                    // An alien that first looks while the track waits hears no song until then.
                    let first_look = if back { Some(Cue::SongChange) } else { None };
                    assert_eq!(cues(&steps[2..]), [first_look], "{mode:?}, back: {back}");
                }
            }
        }

        #[test]
        fn a_personal_queue_taking_the_stage_is_a_new_song() {
            let mut s = room();
            let me = MemberIdx(0);
            let shown = Shown::new();
            publish(&mut s, 0, 0);
            let enqueue = Intent::Enqueue {
                title: "song".into(),
                duration_ms: Some(1000),
            };
            go(&mut s, 1, enqueue.clone());
            go(&mut s, 1, enqueue);
            let mut steps = vec![OnAir::of(&s, me, &shown)];
            let queue = StreamKey {
                member: MemberIdx(1),
                source: SourceId::QUEUE,
            };
            // Open mode puts the queue on stage before its owner's queue task publishes it.
            go(&mut s, 1, Intent::TakeStage(queue));
            assert_eq!(s.first_seat(), Some(queue));
            steps.push(OnAir::of(&s, me, &shown));
            publish(&mut s, 1, SourceId::QUEUE.0);
            steps.push(OnAir::of(&s, me, &shown));
            for _ in 0..2 {
                let e = s.playing_tracks().next().unwrap();
                let (id, play) = (e.id, e.played);
                go(&mut s, 1, Intent::TrackEnded { id, play });
                steps.push(OnAir::of(&s, me, &shown));
            }
            assert_eq!(
                cues(&steps),
                [
                    Some(Cue::SongChange), // the queue took the stage: its first track is the song
                    None,                  // its owner published it
                    Some(Cue::SongChange), // the next track
                    Some(Cue::StageEmpty), // the queue ran out and left the stage free
                ]
            );
        }

        #[test]
        fn in_multi_a_member_hears_about_its_own_seat_else_the_first() {
            let mut s = room();
            let (host, ann) = (MemberIdx(0), MemberIdx(1));
            let bo = MemberIdx(2);
            join(&mut s, PeerId([2; 32]), "m2".into(), PeerAddr::default()).unwrap();
            publish(&mut s, 1, 0);
            go(&mut s, 0, Intent::SetMode(ModeKind::Multi));
            publish(&mut s, 2, 0);
            let key = |m: MemberIdx| StreamKey {
                member: m,
                source: SourceId(0),
            };
            let mut shown = Shown::new();
            shown.insert(key(ann), song("Ann's"));
            shown.insert(key(bo), song("Bo's"));
            let on_air = |me| match OnAir::of(&s, me, &shown) {
                OnAir::Live { key, song } => (key.member, song.map(|(t, _)| t)),
                other => panic!("{other:?}"),
            };
            assert_eq!(on_air(ann), (ann, Some("Ann's".into())));
            assert_eq!(on_air(bo), (bo, Some("Bo's".into())), "its own seat");
            assert_eq!(
                on_air(host),
                (ann, Some("Ann's".into())),
                "no seat: the first"
            );
        }
    }

    mod scenes {
        use std::sync::Arc;

        use super::*;
        use crate::ids::{PeerAddr, SourceId};
        use crate::playing::Playing;
        use crate::room::{
            Intent, ModeKind, SourceInfo, SourceKind, apply, join, leave, move_host, tick,
        };

        const ME: MemberIdx = MemberIdx(1);
        const MINUTE: u64 = 60_000;

        /// A room of `n` members, member 0 its host, watched by member 1's alien at noon.
        struct Watch {
            s: RoomState,
            shown: Shown,
            scene: Scene,
            now: u64,
            hour: u8,
        }

        impl Watch {
            fn new(n: u8) -> Watch {
                let mut s = RoomState::default();
                for i in 0..n {
                    join(
                        &mut s,
                        PeerId([i; 32]),
                        format!("m{i}").into(),
                        PeerAddr::default(),
                    )
                    .unwrap();
                }
                let shown = Shown::new();
                let scene = Scene::new(&s, ME, &shown, 0);
                Watch {
                    s,
                    shown,
                    scene,
                    now: 0,
                    hour: 12,
                }
            }

            fn look(&mut self) -> Option<Cue> {
                self.scene
                    .look(&self.s, ME, &self.shown, self.now, self.hour)
            }

            /// Hears `secs` of the song at `level` with no beat, every 250 ms, and does not look.
            fn hear(&mut self, secs: u64, level: f32) {
                for _ in 0..secs * 4 {
                    self.now += 250;
                    self.scene.hear(Heard { level, beats: 0 }, self.now);
                }
            }

            fn go(&mut self, who: u8, intent: Intent) -> Option<Cue> {
                apply(&mut self.s, MemberIdx(who), intent, self.now).unwrap();
                self.look()
            }

            fn at(&mut self, ms: u64) -> Option<Cue> {
                self.now = ms;
                self.look()
            }

            fn share(&mut self, who: u8, src: u8) -> Option<Cue> {
                let info = SourceInfo {
                    label: "x".into(),
                    kind: SourceKind::Apps,
                    remote: Default::default(),
                };
                self.go(who, Intent::Publish(SourceId(src), info))
            }

            /// Member `who`'s share `src` shows `title`, paused or not.
            fn song(&mut self, who: u8, src: u8, title: &str, paused: bool) -> Option<Cue> {
                let key = StreamKey {
                    member: MemberIdx(who),
                    source: SourceId(src),
                };
                let p = Playing {
                    title: title.into(),
                    artist: "band".into(),
                    art: None,
                    paused,
                };
                self.shown.insert(key, Arc::new(p));
                self.look()
            }

            fn enqueue(&mut self, who: u8, minutes: u32) -> u32 {
                let id = self.s.next_queue_id;
                let intent = Intent::Enqueue {
                    title: format!("t{id}"),
                    duration_ms: Some(minutes * 60_000),
                };
                apply(&mut self.s, MemberIdx(who), intent, self.now).unwrap();
                id
            }

            fn end(&mut self, id: u32) -> Option<Cue> {
                let e = self.s.queue.iter().find(|e| e.id == id).unwrap();
                let (owner, play) = (e.owner.0, e.played);
                self.go(owner, Intent::TrackEnded { id, play })
            }

            fn effects(&mut self, id: u32, f: impl Fn(&mut Effects)) -> Option<Cue> {
                let e = self.s.queue.iter().find(|e| e.id == id).unwrap();
                let (owner, mut fx) = (e.owner.0, e.effects);
                f(&mut fx);
                self.go(owner, Intent::SetEffects { id, effects: fx })
            }

            fn love(&mut self, who: u8, loves: bool) -> Option<Cue> {
                self.s
                    .members
                    .get_mut(&MemberIdx(who))
                    .unwrap()
                    .loves_current = loves;
                self.look()
            }
        }

        /// A room in Queue mode with `tracks` of member 1's, `minutes` long, the first on stage.
        fn queued(tracks: usize, minutes: u32) -> (Watch, Vec<u32>) {
            let mut w = Watch::new(2);
            w.go(0, Intent::SetMode(ModeKind::Queue));
            let ids = (0..tracks).map(|_| w.enqueue(1, minutes)).collect();
            assert_eq!(w.share(1, SourceId::QUEUE.0), Some(Cue::FirstSong));
            (w, ids)
        }

        #[test]
        fn the_first_song_of_the_session_then_the_next() {
            let mut w = Watch::new(2);
            assert_eq!(w.share(0, 0), Some(Cue::FirstSong));
            assert_eq!(w.song(0, 0, "one", false), None);
            w.now = MINUTE;
            assert_eq!(w.song(0, 0, "two", false), Some(Cue::SongChange));
            // An alien that joins while a song plays never calls a later one the first.
            let mut late = Scene::new(&w.s, ME, &w.shown, 0);
            w.now = 2 * MINUTE;
            w.shown.clear();
            assert_eq!(w.song(0, 0, "three", false), Some(Cue::SongChange));
            assert_eq!(
                late.look(&w.s, ME, &w.shown, w.now, 12),
                Some(Cue::SongChange)
            );
        }

        #[test]
        fn members_coming_going_the_host_and_the_mode() {
            let mut w = Watch::new(3);
            let arrive = |w: &mut Watch, key: u8| {
                let name = format!("new{key}");
                let who = join(
                    &mut w.s,
                    PeerId([key; 32]),
                    name.into(),
                    PeerAddr::default(),
                );
                assert_eq!(
                    w.look(),
                    None,
                    "the welcome waits for the newcomer's screen"
                );
                who.unwrap()
            };
            arrive(&mut w, 9);
            assert_eq!(w.at(GREET_AFTER_MS - 1), None);
            assert_eq!(w.at(GREET_AFTER_MS), Some(Cue::Join));
            assert_eq!(w.at(GREET_AFTER_MS + 1), None, "once");
            // A new song as the welcome falls due goes first, and the welcome comes next.
            arrive(&mut w, 8);
            w.now = 3 * GREET_AFTER_MS;
            assert_eq!(w.share(0, 0), Some(Cue::FirstSong));
            assert_eq!(w.look(), Some(Cue::Join));
            // A friend who leaves before the welcome gets a goodbye instead.
            let brief = arrive(&mut w, 7);
            leave(&mut w.s, brief);
            assert_eq!(w.at(4 * GREET_AFTER_MS), Some(Cue::Leave));
            assert_eq!(w.at(5 * GREET_AFTER_MS), None);
            assert_eq!(
                w.go(0, Intent::SetMode(ModeKind::Elected)),
                Some(Cue::ModeChange)
            );
            // The host hands off and leaves: a new host, not a member leaving.
            move_host(&mut w.s, ME).unwrap();
            assert_eq!(w.look(), Some(Cue::HostChange));
            assert_eq!(w.look(), None);
        }

        #[test]
        fn a_skip_a_natural_end_a_repeat_and_the_last_song() {
            let (mut w, ids) = queued(4, 3);
            // Skipped a minute in: well before its 3 minutes.
            w.now = MINUTE;
            assert_eq!(w.go(0, Intent::Skip(ids[0])), Some(Cue::Skip));
            // Played to its end, give or take a second.
            w.now = MINUTE + 3 * MINUTE - 1_000;
            assert_eq!(w.end(ids[1]), Some(Cue::SongChange));
            // Set to play once more while it plays, then it ends and plays again.
            assert_eq!(
                w.go(
                    1,
                    Intent::SetRepeat {
                        id: ids[2],
                        repeat: Repeat::Times(1)
                    }
                ),
                Some(Cue::Looped)
            );
            w.now += 3 * MINUTE;
            assert_eq!(w.end(ids[2]), Some(Cue::Repeat));
            w.now += 3 * MINUTE;
            assert_eq!(w.end(ids[2]), Some(Cue::LastSong));
            w.now += 3 * MINUTE;
            assert_eq!(w.end(ids[3]), Some(Cue::StageEmpty));
        }

        #[test]
        fn a_skip_counts_the_speed_a_track_plays_at() {
            let (mut w, ids) = queued(2, 4);
            assert_eq!(w.effects(ids[0], |fx| fx.speed = 200), Some(Cue::SpeedUp));
            // Four minutes at double speed take two.
            w.now = 2 * MINUTE;
            assert_eq!(w.end(ids[0]), Some(Cue::LastSong));
        }

        #[test]
        fn each_change_to_how_the_track_sounds() {
            let (mut w, ids) = queued(2, 3);
            let id = ids[0];
            assert_eq!(w.effects(id, |fx| fx.speed = 125), Some(Cue::SpeedUp));
            assert_eq!(w.effects(id, |fx| fx.speed = 75), Some(Cue::SlowDown));
            assert_eq!(w.effects(id, |fx| fx.bass_db = 6), Some(Cue::Bass));
            assert_eq!(w.effects(id, |fx| fx.reverb = 40), Some(Cue::Reverb));
            assert_eq!(w.effects(id, |fx| fx.pitch = Some(-3)), Some(Cue::Pitch));
            // Turning an effect down says nothing.
            assert_eq!(w.effects(id, |fx| fx.bass_db = 0), None);
            assert_eq!(
                w.go(
                    1,
                    Intent::SetRepeat {
                        id,
                        repeat: Repeat::Loop
                    }
                ),
                Some(Cue::Looped)
            );
        }

        #[test]
        fn a_queue_that_runs_out_in_open_mode_frees_the_stage() {
            let mut w = Watch::new(2);
            let id = w.enqueue(1, 3);
            let queue = StreamKey {
                member: ME,
                source: SourceId::QUEUE,
            };
            assert_eq!(w.go(1, Intent::TakeStage(queue)), Some(Cue::FirstSong));
            w.now = 3 * MINUTE;
            assert_eq!(w.end(id), Some(Cue::StageFree));
        }

        #[test]
        fn the_stage_changing_hands_by_mode() {
            let mut w = Watch::new(3);
            let mine = StreamKey {
                member: MemberIdx(0),
                source: SourceId(0),
            };
            let theirs = StreamKey {
                member: MemberIdx(2),
                source: SourceId(0),
            };
            w.share(0, 0);
            w.share(2, 0);
            // Open: another member takes the stage.
            w.now = MINUTE;
            assert_eq!(w.go(2, Intent::TakeStage(theirs)), Some(Cue::Takeover));
            // Elected: a vote moves it.
            assert_eq!(
                w.go(0, Intent::SetMode(ModeKind::Elected)),
                Some(Cue::ModeChange)
            );
            w.now = 2 * MINUTE;
            assert_eq!(w.go(0, Intent::Vote(Some(mine))), Some(Cue::Voted));
            // Round robin: the turn passes.
            let turns = ModeKind::RoundRobin { turn_ms: MINUTE };
            assert_eq!(w.go(0, Intent::SetMode(turns)), Some(Cue::ModeChange));
            w.now = 4 * MINUTE;
            tick(&mut w.s, w.now);
            assert_eq!(w.look(), Some(Cue::NewTurn));
        }

        #[test]
        fn a_song_loved_by_me_then_by_the_room() {
            let mut w = Watch::new(4);
            w.share(0, 0);
            w.song(0, 0, "one", false);
            assert_eq!(w.love(1, true), Some(Cue::Loved));
            assert_eq!(w.love(2, true), None, "two of four is no crowd");
            assert_eq!(w.love(3, true), Some(Cue::Crowd));
            // Each comes once a song.
            w.love(1, false);
            assert_eq!(w.love(1, true), None);
            // The host clears every heart when the play changes.
            w.now = MINUTE;
            for who in 1..4 {
                w.s.members.get_mut(&MemberIdx(who)).unwrap().loves_current = false;
            }
            assert_eq!(w.song(0, 0, "two", false), Some(Cue::SongChange));
            assert_eq!(w.love(1, true), Some(Cue::Loved));
        }

        #[test]
        fn a_share_that_pauses_skips_and_comes_back_to_a_song() {
            let mut w = Watch::new(2);
            w.share(0, 0);
            w.song(0, 0, "one", false);
            assert_eq!(w.song(0, 0, "one", true), Some(Cue::Paused));
            assert_eq!(w.song(0, 0, "one", false), None);
            // A song that changes within seconds of its start was skipped on the player.
            w.now = MINUTE;
            assert_eq!(w.song(0, 0, "two", false), Some(Cue::SongChange));
            w.now = MINUTE + 5_000;
            assert_eq!(w.song(0, 0, "three", false), Some(Cue::Skip));
            w.now = 5 * MINUTE;
            assert_eq!(w.song(0, 0, "one", false), Some(Cue::Repeat));
        }

        #[test]
        fn late_at_night_once_a_night() {
            let mut w = Watch::new(2);
            w.share(0, 0);
            w.song(0, 0, "s0", false);
            w.hour = 1;
            for (t, cue) in [(1, Cue::LateNight), (2, Cue::SongChange)] {
                w.now = t * MINUTE;
                assert_eq!(w.song(0, 0, &format!("s{t}"), false), Some(cue));
            }
            w.hour = 9;
            w.now = 3 * MINUTE;
            assert_eq!(w.song(0, 0, "day", false), Some(Cue::SongChange));
            w.hour = 23;
            w.now = 4 * MINUTE;
            assert_eq!(w.song(0, 0, "night", false), Some(Cue::LateNight));
        }

        #[test]
        fn time_passing_a_long_song_a_lull_and_a_long_empty_stage() {
            let mut w = Watch::new(2);
            assert_eq!(w.at(LONG_EMPTY_MS - 1), None);
            assert_eq!(w.at(LONG_EMPTY_MS), Some(Cue::LongEmpty));
            assert_eq!(w.at(LONG_EMPTY_MS + MINUTE), None, "once an empty spell");
            let start = 10 * MINUTE;
            w.now = start;
            w.share(0, 0);
            w.scene.heard(start);
            w.song(0, 0, "epic", false);
            assert_eq!(w.at(start + LONG_SONG_MS - 1), None);
            assert_eq!(w.at(start + LONG_SONG_MS), Some(Cue::LongSong));
            assert_eq!(w.at(start + LULL_MS - 1), None);
            assert_eq!(w.at(start + LULL_MS), Some(Cue::Lull));
            assert_eq!(w.at(start + 2 * LULL_MS), None, "once a lull");
            w.scene.heard(start + 2 * LULL_MS);
            assert_eq!(w.at(start + 3 * LULL_MS), Some(Cue::Lull));
        }

        fn playing() -> Watch {
            let mut w = Watch::new(2);
            w.share(0, 0);
            w.song(0, 0, "one", false);
            w.hear(30, 0.4);
            w
        }

        #[test]
        fn a_sound_cue_reaches_the_look_while_the_song_stays() {
            let mut w = playing();
            assert_eq!(w.look(), None);
            w.hear(10, 0.8);
            assert_eq!(w.look(), Some(Cue::Loud));
            assert_eq!(w.look(), None, "once");
        }

        #[test]
        fn a_new_song_before_the_look_drops_the_sound_cue() {
            let mut w = playing();
            w.hear(10, 0.8);
            assert_eq!(w.song(0, 0, "two", false), Some(Cue::SongChange));
            assert_eq!(w.look(), None);
        }

        #[test]
        fn nothing_is_heard_while_the_stage_is_empty_or_the_song_shows_paused() {
            let mut w = Watch::new(2);
            w.hear(30, 0.4);
            w.hear(10, 0.8);
            assert_eq!(w.look(), None, "empty stage");
            w.share(0, 0);
            w.song(0, 0, "one", false);
            assert_eq!(w.song(0, 0, "one", true), Some(Cue::Paused));
            w.hear(30, 0.4);
            w.hear(10, 0.8);
            assert_eq!(w.look(), None, "paused");
            w.song(0, 0, "one", false);
            w.hear(30, 0.4);
            w.hear(10, 0.8);
            assert_eq!(w.look(), Some(Cue::Loud), "heard once it plays");
        }
    }
}
