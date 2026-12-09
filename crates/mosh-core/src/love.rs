//! A member who favorites the song on stage tells its owner, through the host.
//!
//! The member names the play it saw, never a title: the host knows the play's owner and title from
//! the room state and its song board. The host forwards a love only for a play on stage now (on any seat), at
//! most once per member and play, never from the play's own owner, and only to that owner. A love
//! for an owner who is away waits on the host until the owner is back. Nothing goes back to the
//! member who loved, so it learns nothing new. The owner checks the message again against its own
//! view, so a host cannot make it show a name or a title the room does not hold, nor show one love
//! twice.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use crate::playing::{Playing, Shown};
use crate::room::RoomState;
use crate::wire::MAX_MEMBERS;

/// A song on stage, as a member names it. Fixed size, with no text in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Play {
    /// The queued track on stage, by its queue entry.
    Queued { entry: u32 },
    /// A live share's song, by its stream and the [`song_digest`] of its title and artist, so a
    /// love that crosses a track change in flight names a song that is no longer on stage.
    Live { key: StreamKey, song: u32 },
}

/// The owner's toast: `name` loved `title`. Both come from the owner's own view of the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loved {
    pub name: String,
    pub title: String,
}

/// A short fingerprint of a song's title and artist: FNV-1a 32 over both, apart by a control
/// character neither may hold. The same in every build, since members compare it.
pub fn song_digest(p: &Playing) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in p.title.bytes().chain([0x1f]).chain(p.artist.bytes()) {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// The plays on stage, one for each seat that has one, in seat order. A live share's play is its
/// song, so a seat whose share shows none has no play, and a queue seat's is its owner's playing
/// track ([`RoomState::playing_track`]). The same rule as [`crate::controls::stage_controls`]
/// gives each seat's entry.
pub fn stage_plays(state: &RoomState, shown: &Shown) -> Vec<Play> {
    state
        .stage
        .iter()
        .map(|seat| seat.key)
        .filter(|k| state.is_published(*k))
        .filter_map(|key| {
            if key.source == SourceId::QUEUE {
                let track = state.playing_track(key.member)?;
                Some(Play::Queued { entry: track.id })
            } else {
                let song = shown.get(&key)?;
                Some(Play::Live {
                    key,
                    song: song_digest(song),
                })
            }
        })
        .collect()
}

/// The member whose play `play` is, while the room lists it.
pub fn owner(state: &RoomState, play: Play) -> Option<MemberIdx> {
    let who = match play {
        Play::Queued { entry } => state.queue.iter().find(|e| e.id == entry)?.owner,
        Play::Live { key, .. } => key.member,
    };
    state.members.contains_key(&who).then_some(who)
}

fn seat_of(state: &RoomState, play: Play) -> Option<StreamKey> {
    owner(state, play)
        .and_then(|o| state.seat_of(o))
        .map(|s| s.key)
}

/// How many loves a [`Loves`] keeps. Past it, it forgets the oldest first.
pub const MAX_LOVES_KEPT: usize = 1024;

/// How many loves for owners who are away a [`Loves`] holds. Past it, it drops the oldest first.
const MAX_HELD: usize = 64;

/// Which member loved which owner's play: one love per member, owner and play, whatever plays come
/// between, so a member who takes the stage away and gives it back cannot love the same play again.
/// The host keeps one to forward, and each owner one to show. A member is its peer, not its index,
/// which a member who joins later may take. A play names its owner by index, so each love keeps
/// the owner's peer too: a love for an owner who left is not one for the member who takes its index
/// and plays the same song. It keeps at most [`MAX_LOVES_KEPT`] loves and forgets the
/// oldest first. Each love it keeps was for a play on stage when it came, so forgetting one takes
/// that many newer loves over many plays, and an owner keeps only loves of its own plays. The host
/// also holds up to `MAX_HELD` loves for owners who are away, until each is back ([`Loves::back`]).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Loves {
    /// Each love by peer: the owner, the sender and the play.
    kept: BTreeSet<(PeerId, PeerId, Play)>,
    /// The loves in `kept`, oldest first.
    order: VecDeque<(PeerId, PeerId, Play)>,
    /// Loves for an owner who is away, oldest first, by peer as in `kept`.
    held: VecDeque<(PeerId, PeerId, Play)>,
}

impl Loves {
    /// Keeps `who`'s love for `owner`'s `play`. True the first time, false when it is kept already.
    fn first(&mut self, owner: PeerId, who: PeerId, play: Play) -> bool {
        let love = (owner, who, play);
        if !self.kept.insert(love) {
            return false;
        }
        self.order.push_back(love);
        if self.order.len() > MAX_LOVES_KEPT
            && let Some(old) = self.order.pop_front()
        {
            self.kept.remove(&old);
        }
        true
    }

    /// The host: a love from `from` that names `named`, while `now` is the play on stage. Returns
    /// the member to tell, the play's owner, or None to drop it without a word: a play that is not
    /// on stage, the sender's own play, a sender the room does not list, an owner who is away, or
    /// a second love from the sender for this play. It keeps the love only when it returns the
    /// owner. It holds a love for an owner who is away, once, for [`Loves::back`].
    pub fn take(
        &mut self,
        state: &RoomState,
        now: &[Play],
        from: MemberIdx,
        named: Play,
    ) -> Option<MemberIdx> {
        if !now.contains(&named) {
            return None;
        }
        let peer = state.members.get(&from)?.peer;
        let to = owner(state, named).filter(|o| *o != from)?;
        let o = state.members.get(&to)?;
        if o.is_away() {
            let love = (o.peer, peer, named);
            if !self.held.contains(&love) {
                if self.held.len() >= MAX_HELD {
                    self.held.pop_front();
                }
                self.held.push_back(love);
            }
            return None;
        }
        self.first(o.peer, peer, named).then_some(to)
    }

    /// The host: `who` is back. Takes out the loves held for it while it was away, oldest first,
    /// each as its sender's index now and the play. It drops those whose sender the room no
    /// longer lists, and those for a play that is not `who`'s now: an owner who left for good
    /// and came back has a new index, and the member who took its old one may play the same
    /// song. None while `who` is away. It keeps none: the host passes each to [`Loves::take`] as
    /// a new love.
    pub fn back(&mut self, state: &RoomState, who: MemberIdx) -> Vec<(MemberIdx, Play)> {
        let Some(to) = state.members.get(&who).filter(|m| !m.is_away()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        self.held.retain(|&(o, from, play)| {
            if o != to.peer {
                return true;
            }
            let sender = state.members.iter().find(|(_, m)| m.peer == from);
            if owner(state, play) == Some(who) {
                out.extend(sender.map(|(i, _)| (*i, play)));
            }
            false
        });
        out
    }

    /// The host: the members whose love for `play` it keeps, oldest first, by their index now.
    /// Only loves for the play's owner now count, and none while the room does not list it. It
    /// leaves out a sender the room no longer lists.
    pub fn senders(&self, state: &RoomState, play: Play) -> Vec<MemberIdx> {
        let Some(to) = owner(state, play).and_then(|o| state.members.get(&o)) else {
            return Vec::new();
        };
        self.order
            .iter()
            .filter(|&&(o, _, p)| o == to.peer && p == play)
            .filter_map(|(_, peer, _)| {
                let (idx, _) = state.members.iter().find(|(_, m)| m.peer == *peer)?;
                Some(*idx)
            })
            .collect()
    }

    /// The owner `me`: the host says `by` loved `play`. Returns [`told`]'s toast the first time
    /// `by` loves this play, and None after. A love that does not hold up is dropped without being
    /// kept, so it cannot use up a later one.
    pub fn heard(
        &mut self,
        state: &RoomState,
        shown: &Shown,
        me: MemberIdx,
        by: MemberIdx,
        play: Play,
    ) -> Option<Loved> {
        let loved = told(state, shown, me, by, play)?;
        let mine = state.members.get(&me)?.peer;
        let peer = state.members.get(&by)?.peer;
        self.first(mine, peer, play).then_some(loved)
    }
}

/// How many times a member may turn its [`Member::loves_current`] flag on or off during one play.
/// Each change sends the room a new state, so a member cannot make the host flood it.
///
/// [`Member::loves_current`]: crate::room::Member::loves_current
pub const MAX_FLAG_CHANGES: u8 = 4;

/// Change counts a [`Fans`] keeps before it drops those of members who left. Above
/// [`MAX_MEMBERS`], so dropping them always makes room.
const MAX_CHANGE_COUNTS: usize = 64;
const _: () = assert!(MAX_CHANGE_COUNTS > MAX_MEMBERS);

/// The host's record behind each member's `loves_current` flag: each member's last word, the play
/// the flags are for, and how often each member's flag changed during it. Words and changes are
/// kept by peer key, so a member who takes the index of one who left starts with none. A change
/// count lasts the play, as an intent bucket outlives its member, so leaving and rejoining refills
/// nothing, up to `MAX_CHANGE_COUNTS` devices. Past them it drops the counts of members who left,
/// so one who left gets its changes back only after that many other devices changed their flags
/// during the play. A flag is on exactly when its member's word names a play on stage, within
/// [`MAX_FLAG_CHANGES`]. A play is one seat's, so in Multi the plays are the seats' and "during the
/// play" means while the set of plays stays the same. Each flag that is on names its seat in
/// [`Member::loves_seat`], and a change of seat counts as a change. Pure: the caller passes
/// [`stage_plays`].
///
/// [`Member::loves_seat`]: crate::room::Member::loves_seat
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Fans {
    /// None until the first [`Fans::follow`], so a new host replaces every flag it inherited.
    plays: Option<Vec<Play>>,
    /// The play each member last said it loves. A word for a play the host does not show yet, as
    /// after a host change before the stage's song reaches it, takes effect when the play does.
    words: BTreeMap<PeerId, Play>,
    /// How often each member's flag changed during the play. A flag that never changed has none.
    changes: BTreeMap<PeerId, u8>,
}

impl Fans {
    /// Sets every member's flag for the play on stage from its last word, when that play is not
    /// the one the flags are for: a new play, or the first call on a new host. Returns true when
    /// that changed the state, whose epoch it then bumps. The host calls it after every change to
    /// the state or the songs, before the state goes out.
    pub fn follow(&mut self, state: &mut RoomState, now: &[Play]) -> bool {
        if self.plays.as_deref() == Some(now) {
            return false;
        }
        self.plays = Some(now.to_vec());
        self.changes.clear();
        self.forget_gone(state);
        let flags: Vec<(bool, Option<StreamKey>)> = state
            .members
            .values()
            .map(|m| {
                let word = self.words.get(&m.peer).filter(|w| now.contains(w));
                (word.is_some(), word.and_then(|w| seat_of(state, *w)))
            })
            .collect();
        let mut changed = false;
        for (m, (on, seat)) in state.members.values_mut().zip(flags) {
            changed |= std::mem::replace(&mut m.loves_current, on) != on;
            changed |= std::mem::replace(&mut m.loves_seat, seat) != seat;
        }
        if changed {
            state.epoch = state.epoch.saturating_add(1);
        }
        changed
    }

    /// `from` says it loves `named`, or with None that it loves nothing on stage. Keeps the word
    /// for a member the room lists, and sets its flag to whether the word names the play on stage,
    /// at most [`MAX_FLAG_CHANGES`] times per play, and its seat with it. Returns true when the
    /// flag or its seat changed, and bumps the epoch then.
    pub fn set(
        &mut self,
        state: &mut RoomState,
        now: &[Play],
        from: MemberIdx,
        named: Option<Play>,
    ) -> bool {
        self.follow(state, now);
        self.forget_gone(state);
        let on = named.is_some_and(|p| now.contains(&p));
        let seat = named.filter(|_| on).and_then(|p| seat_of(state, p));
        let Some(m) = state.members.get_mut(&from) else {
            return false;
        };
        match named {
            Some(play) => self.words.insert(m.peer, play),
            None => self.words.remove(&m.peer),
        };
        let n = self.changes.get(&m.peer).copied().unwrap_or(0);
        if (m.loves_current, m.loves_seat) == (on, seat) || n >= MAX_FLAG_CHANGES {
            return false;
        }
        m.loves_current = on;
        m.loves_seat = seat;
        let peer = m.peer;
        if self.changes.len() >= MAX_CHANGE_COUNTS && !self.changes.contains_key(&peer) {
            self.changes
                .retain(|p, _| state.members.values().any(|m| m.peer == *p));
        }
        self.changes.insert(peer, n + 1);
        state.epoch = state.epoch.saturating_add(1);
        true
    }

    /// Drops the words of members the room no longer lists, so at most one word per member stays.
    /// A member who left takes its word along by the next word or play.
    fn forget_gone(&mut self, state: &RoomState) {
        self.words
            .retain(|peer, _| state.members.values().any(|m| m.peer == *peer));
    }
}

/// The toast for the owner `me` when `by` loved `play`, given the songs this member sees, or
/// None when the love does not hold up against this member's view: a play that is not on stage or
/// not mine, or a love from myself or from a member the room does not list. The name and title
/// come from this member's own view.
pub fn told(
    state: &RoomState,
    shown: &Shown,
    me: MemberIdx,
    by: MemberIdx,
    play: Play,
) -> Option<Loved> {
    if !stage_plays(state, shown).contains(&play) || owner(state, play) != Some(me) || by == me {
        return None;
    }
    let name = state.members.get(&by)?.name.clone();
    let title = match play {
        Play::Queued { entry } => state.queue.iter().find(|e| e.id == entry)?.title.clone(),
        Play::Live { key, .. } => shown.get(&key)?.title.clone(),
    };
    Some(Loved { name, title })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::ids::{PeerAddr, PeerId};
    use crate::room::{Intent, ModeKind, SourceInfo, SourceKind, apply, away, join, leave};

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

    fn song(title: &str) -> Playing {
        Playing {
            title: title.into(),
            artist: "The Artist".into(),
            art: None,
            paused: false,
        }
    }

    /// Members 0 (the host), 1 and 2, with member 1's live share on stage.
    fn live() -> RoomState {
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
        publish(&mut s, 1, 1, SourceKind::System);
        go(&mut s, 1, Intent::TakeStage(key(1, 1)));
        s
    }

    /// Members 0, 1 and 2 in Queue mode, with member 1's track `Night` at the head and playing.
    fn queued() -> RoomState {
        let mut s = live();
        go(&mut s, 1, Intent::Unpublish(SourceId(1)));
        go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
        let title = "Night".into();
        go(
            &mut s,
            1,
            Intent::Enqueue {
                title,
                duration_ms: None,
            },
        );
        publish(&mut s, 1, SourceId::QUEUE.0, SourceKind::File);
        s
    }

    fn m(i: u8) -> MemberIdx {
        MemberIdx(i)
    }

    fn songs(s: &RoomState, song: Option<&Playing>) -> Shown {
        let key = s.first_seat();
        key.zip(song)
            .map(|(k, p)| (k, Arc::new(p.clone())))
            .into_iter()
            .collect()
    }

    fn current_play(s: &RoomState, song: Option<&Playing>) -> Option<Play> {
        stage_plays(s, &songs(s, song)).into_iter().next()
    }

    fn plays(now: Option<Play>) -> Vec<Play> {
        now.into_iter().collect()
    }

    #[test]
    fn a_digest_is_the_same_in_every_build() {
        assert_eq!(song_digest(&song("")), song_digest(&song("")));
        let p = Playing {
            title: "a".into(),
            artist: String::new(),
            art: None,
            paused: false,
        };
        // FNV-1a 32 of "a\x1f".
        assert_eq!(song_digest(&p), 0x3224_db49);
        let mut moved = song("One");
        moved.artist = String::new();
        let mut q = song("One");
        q.title = "One\u{1f}".into();
        q.artist = String::new();
        assert_ne!(song_digest(&moved), song_digest(&q));
    }

    /// A love held for an owner who then left is not for the member who takes its index, even
    /// when that member plays the same song from the same share.
    #[test]
    fn a_love_held_for_an_owner_who_left_never_reaches_the_newcomer_at_its_index() {
        let mut s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let play = now.unwrap();
        let mut loves = Loves::default();
        let gone = s.members[&m(1)].peer;
        away(&mut s, m(1), 20_000);
        assert_eq!(loves.take(&s, &plays(now), m(2), play), None, "held");
        leave(&mut s, m(1));
        let newcomer = join(&mut s, PeerId([7; 32]), "m7".into(), PeerAddr::default()).unwrap();
        assert_eq!(newcomer, m(1), "the lowest free index");
        publish(&mut s, 1, 1, SourceKind::System);
        go(&mut s, 1, Intent::TakeStage(key(1, 1)));
        assert_eq!(current_play(&s, Some(&one)), now, "the same play");
        let rejoined = join(&mut s, gone, "m1".into(), PeerAddr::default()).unwrap();
        assert_eq!(
            loves.back(&s, rejoined),
            [],
            "the play is the newcomer's now"
        );
    }

    /// What the host says again to an owner who rejoins: the senders of the loves it keeps for a
    /// play, oldest first, each by the index it has now, and not the member who took a sender's
    /// old index.
    #[test]
    fn the_senders_of_a_play_are_listed_oldest_first_by_their_index_now() {
        let mut s = live();
        let three = join(&mut s, PeerId([3; 32]), "m3".into(), PeerAddr::default()).unwrap();
        let now = current_play(&s, Some(&song("One")));
        let play = now.unwrap();
        let mut loves = Loves::default();
        for who in [three, m(2), m(0)] {
            assert_eq!(loves.take(&s, &plays(now), who, play), Some(m(1)));
        }
        assert_eq!(loves.senders(&s, play), [three, m(2), m(0)]);
        leave(&mut s, m(2));
        assert_eq!(loves.senders(&s, play), [three, m(0)], "one who left");
        let newcomer = join(&mut s, PeerId([8; 32]), "m8".into(), PeerAddr::default()).unwrap();
        assert_eq!(newcomer, m(2), "the lowest free index");
        let back = join(&mut s, PeerId([2; 32]), "m2".into(), PeerAddr::default()).unwrap();
        assert_eq!(loves.senders(&s, play), [three, back, m(0)]);
        assert_eq!(loves.senders(&s, Play::Queued { entry: 9 }), []);
    }

    /// A love kept for an owner who left is not one for the member who takes its index and plays
    /// the same song from the same share: the host says none of it again to the newcomer, and the
    /// sender may love the newcomer's song.
    #[test]
    fn a_love_kept_for_an_owner_who_left_is_not_one_for_the_newcomer_at_its_index() {
        let mut s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let play = now.unwrap();
        let mut loves = Loves::default();
        assert_eq!(loves.take(&s, &plays(now), m(2), play), Some(m(1)));
        assert_eq!(loves.senders(&s, play), [m(2)]);
        leave(&mut s, m(1));
        assert_eq!(loves.senders(&s, play), [], "no owner");
        let newcomer = join(&mut s, PeerId([9; 32]), "m9".into(), PeerAddr::default()).unwrap();
        assert_eq!(newcomer, m(1), "the lowest free index");
        publish(&mut s, 1, 1, SourceKind::System);
        go(&mut s, 1, Intent::TakeStage(key(1, 1)));
        assert_eq!(current_play(&s, Some(&one)), now, "the same play");
        assert_eq!(loves.senders(&s, play), [], "not a love for the newcomer");
        assert_eq!(
            loves.take(&s, &plays(now), m(2), play),
            Some(m(1)),
            "a first love for the newcomer's song"
        );
        assert_eq!(loves.senders(&s, play), [m(2)]);
    }

    #[test]
    fn the_play_on_stage_is_a_live_song_or_the_queued_track() {
        let s = live();
        assert_eq!(current_play(&s, None), None, "a share that shows no song");
        let one = song("One");
        let play = current_play(&s, Some(&one)).unwrap();
        assert_eq!(
            play,
            Play::Live {
                key: key(1, 1),
                song: song_digest(&one)
            }
        );
        assert_eq!(owner(&s, play), Some(m(1)));

        let s = queued();
        let entry = s.queue[0].id;
        assert_eq!(current_play(&s, Some(&one)), Some(Play::Queued { entry }));
        assert_eq!(owner(&s, Play::Queued { entry }), Some(m(1)));
        assert_eq!(owner(&s, Play::Queued { entry: entry + 1 }), None);

        // In Open mode the queue on stage names its owner's first track, not the room's head.
        let mut open = queued();
        go(&mut open, 0, Intent::SetMode(ModeKind::Open));
        for (who, title) in [(2, "Day"), (1, "Dusk")] {
            let title = title.into();
            let enqueue = Intent::Enqueue {
                title,
                duration_ms: None,
            };
            go(&mut open, who, enqueue);
        }
        go(&mut open, 1, Intent::RemoveQueued(entry));
        go(&mut open, 1, Intent::TakeStage(key(1, SourceId::QUEUE.0)));
        assert_eq!(open.first_seat(), Some(key(1, SourceId::QUEUE.0)));
        assert_eq!(open.queue[0].owner, m(2), "member 2's track is at the head");
        let dusk = open.queue[1].id;
        assert_eq!(
            current_play(&open, None),
            Some(Play::Queued { entry: dusk })
        );

        let mut elected = queued();
        go(&mut elected, 0, Intent::SetMode(ModeKind::Elected));
        assert_eq!(elected.first_seat(), Some(key(1, SourceId::QUEUE.0)));
        let first = elected.queue.iter().find(|e| e.owner == m(1)).unwrap().id;
        assert_eq!(
            current_play(&elected, None),
            Some(Play::Queued { entry: first })
        );
        assert_eq!(current_play(&RoomState::default(), Some(&one)), None);
    }

    #[test]
    fn the_host_forwards_a_love_for_the_play_on_stage_to_its_owner_only_once() {
        let s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let play = now.unwrap();
        let mut loves = Loves::default();
        assert_eq!(
            loves.take(&s, &plays(now), m(2), play),
            Some(m(1)),
            "to the owner"
        );
        assert_eq!(
            loves.take(&s, &plays(now), m(2), play),
            None,
            "once per member"
        );
        assert_eq!(
            loves.take(&s, &plays(now), m(0), play),
            Some(m(1)),
            "the host loves too"
        );
        assert_eq!(
            loves.take(&s, &plays(now), m(1), play),
            None,
            "own track: not forwarded"
        );
        assert_eq!(
            loves.take(&s, &plays(now), m(9), play),
            None,
            "not in the room"
        );

        // The next song is a new play, and a love for the last one is dropped.
        let two = song("Two");
        let next = current_play(&s, Some(&two));
        assert_eq!(
            loves.take(&s, &plays(next), m(2), play),
            None,
            "not the play on stage"
        );
        assert_eq!(
            loves.take(&s, &plays(next), m(2), next.unwrap()),
            Some(m(1))
        );
        assert_eq!(
            loves.take(&s, &plays(None), m(0), next.unwrap()),
            None,
            "nothing on stage"
        );
    }

    #[test]
    fn a_queued_track_is_loved_by_its_entry() {
        let s = queued();
        let now = current_play(&s, None);
        let play = now.unwrap();
        let mut loves = Loves::default();
        assert_eq!(loves.take(&s, &plays(now), m(2), play), Some(m(1)));
        assert_eq!(loves.take(&s, &plays(now), m(2), play), None);
        assert_eq!(loves.take(&s, &plays(now), m(1), play), None, "own track");
        let other = Play::Queued { entry: 77 };
        assert_eq!(
            loves.take(&s, &plays(now), m(0), other),
            None,
            "not on stage"
        );
    }

    #[test]
    fn a_love_needs_its_sender_and_the_owner_in_the_room() {
        let mut s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let mut loves = Loves::default();
        assert_eq!(loves.take(&s, &plays(now), m(2), now.unwrap()), Some(m(1)));
        leave(&mut s, m(2));
        assert_eq!(loves.take(&s, &plays(now), m(2), now.unwrap()), None);
        // The owner left: its play is gone from stage.
        leave(&mut s, m(1));
        let gone = current_play(&s, Some(&one));
        assert_eq!(gone, None);
        assert_eq!(loves.take(&s, &plays(gone), m(0), now.unwrap()), None);
    }

    #[test]
    fn a_love_for_an_owner_who_is_away_waits_until_it_is_back() {
        let mut s = queued();
        join(&mut s, PeerId([3; 32]), "m3".into(), PeerAddr::default()).unwrap();
        let now = current_play(&s, None);
        let play = now.unwrap();
        let mut loves = Loves::default();
        away(&mut s, m(1), 20_000);
        for from in [2, 2, 3] {
            assert_eq!(
                loves.take(&s, &plays(now), m(from), play),
                None,
                "the owner is away"
            );
        }
        assert_eq!(loves.back(&s, m(1)), [], "still away");
        assert_eq!(loves.back(&s, m(2)), [], "not member 2's play");
        leave(&mut s, m(3));
        let peer = s.members[&m(1)].peer;
        join(&mut s, peer, "m1".into(), PeerAddr::default()).unwrap();
        assert_eq!(
            loves.back(&s, m(1)),
            [(m(2), play)],
            "once, and not from the member who left"
        );
        assert_eq!(loves.back(&s, m(1)), [], "taken out");
        assert_eq!(
            loves.take(&s, &plays(now), m(2), play),
            Some(m(1)),
            "sent now"
        );
        assert_eq!(loves.take(&s, &plays(now), m(2), play), None, "once");
    }

    #[test]
    fn loves_held_for_an_owner_who_is_away_drop_the_oldest_past_the_limit() {
        let mut s = live();
        away(&mut s, m(1), 20_000);
        let play = |i: usize| Play::Live {
            key: key(1, 1),
            song: i as u32,
        };
        let mut loves = Loves::default();
        for i in 0..=MAX_HELD {
            assert_eq!(loves.take(&s, &plays(Some(play(i))), m(2), play(i)), None);
        }
        let peer = s.members[&m(1)].peer;
        join(&mut s, peer, "m1".into(), PeerAddr::default()).unwrap();
        let back = loves.back(&s, m(1));
        assert_eq!(back.len(), MAX_HELD);
        assert_eq!(back[0], (m(2), play(1)), "the oldest went");
        assert_eq!(back[MAX_HELD - 1], (m(2), play(MAX_HELD)));
    }

    #[test]
    fn the_owner_shows_a_love_once_with_names_from_its_own_view() {
        let s = live();
        let one = song("One");
        let play = current_play(&s, Some(&one)).unwrap();
        let mut heard = Loves::default();
        let shown = Loved {
            name: "m2".into(),
            title: "One".into(),
        };
        assert_eq!(
            heard.heard(&s, &songs(&s, Some(&one)), m(1), m(2), play),
            Some(shown)
        );
        assert_eq!(
            heard.heard(&s, &songs(&s, Some(&one)), m(1), m(2), play),
            None,
            "twice"
        );
        assert_eq!(
            heard.heard(&s, &songs(&s, Some(&one)), m(1), m(1), play),
            None,
            "from myself"
        );
        assert_eq!(
            heard.heard(&s, &songs(&s, Some(&one)), m(1), m(9), play),
            None,
            "a stranger"
        );
        assert_eq!(
            heard.heard(&s, &songs(&s, Some(&one)), m(2), m(0), play),
            None,
            "not mine"
        );
        let two = song("Two");
        assert_eq!(
            heard.heard(&s, &songs(&s, Some(&two)), m(1), m(0), play),
            None,
            "not on stage"
        );

        let s = queued();
        let play = current_play(&s, None).unwrap();
        let toast = heard.heard(&s, &songs(&s, None), m(1), m(0), play).unwrap();
        assert_eq!((toast.name.as_str(), toast.title.as_str()), ("m0", "Night"));
    }

    #[test]
    fn a_play_that_comes_back_is_not_loved_again() {
        let s = live();
        let (one, two) = (song("One"), song("Two"));
        let x = current_play(&s, Some(&one));
        let y = current_play(&s, Some(&two));
        let mut loves = Loves::default();
        assert_eq!(loves.take(&s, &plays(x), m(2), x.unwrap()), Some(m(1)));
        assert_eq!(
            loves.take(&s, &plays(y), m(2), x.unwrap()),
            None,
            "not on stage"
        );
        assert_eq!(
            loves.take(&s, &plays(y), m(2), y.unwrap()),
            Some(m(1)),
            "the next song"
        );
        assert_eq!(
            loves.take(&s, &plays(x), m(2), x.unwrap()),
            None,
            "the first song came back"
        );

        // The owner: a love it dropped is not kept, and one it showed is not shown again.
        let mut heard = Loves::default();
        let x = x.unwrap();
        assert!(
            heard
                .heard(&s, &songs(&s, Some(&one)), m(1), m(2), x)
                .is_some()
        );
        assert_eq!(
            heard.heard(&s, &songs(&s, Some(&two)), m(1), m(0), x),
            None,
            "not on stage"
        );
        assert!(
            heard
                .heard(&s, &songs(&s, Some(&one)), m(1), m(0), x)
                .is_some(),
            "the dropped love was not kept"
        );
        assert_eq!(
            heard.heard(&s, &songs(&s, Some(&one)), m(1), m(2), x),
            None,
            "came back"
        );
    }

    #[test]
    fn a_member_who_takes_the_index_of_one_who_left_may_love() {
        let mut s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let play = now.unwrap();
        let mut loves = Loves::default();
        let mut heard = Loves::default();
        assert_eq!(loves.take(&s, &plays(now), m(2), play), Some(m(1)));
        assert!(
            heard
                .heard(&s, &songs(&s, Some(&one)), m(1), m(2), play)
                .is_some()
        );
        leave(&mut s, m(2));
        let newcomer = join(&mut s, PeerId([7; 32]), "m7".into(), PeerAddr::default()).unwrap();
        assert_eq!(newcomer, m(2), "the lowest free index");
        assert_eq!(loves.take(&s, &plays(now), m(2), play), Some(m(1)));
        let toast = heard
            .heard(&s, &songs(&s, Some(&one)), m(1), m(2), play)
            .unwrap();
        assert_eq!(toast.name, "m7");
    }

    #[test]
    fn loves_forget_the_oldest_past_the_limit() {
        let mut loves = Loves::default();
        let (o, p) = (PeerId([0; 32]), PeerId([1; 32]));
        let entry = |e: usize| Play::Queued { entry: e as u32 };
        for e in 0..=MAX_LOVES_KEPT {
            assert!(loves.first(o, p, entry(e)));
        }
        assert_eq!(
            (loves.kept.len(), loves.order.len()),
            (MAX_LOVES_KEPT, MAX_LOVES_KEPT)
        );
        assert!(loves.first(o, p, entry(0)), "the oldest was forgotten");
        assert!(
            !loves.first(o, p, entry(MAX_LOVES_KEPT)),
            "a newer one is kept"
        );
    }

    #[test]
    fn the_play_of_a_share_is_the_song_the_room_shows_for_its_seat() {
        let s = live();
        let mut shown = Shown::new();
        assert_eq!(stage_plays(&s, &shown), vec![]);
        shown.insert(key(2, 1), Arc::new(song("Elsewhere")));
        assert_eq!(stage_plays(&s, &shown), vec![], "a share with no seat");
        shown.insert(key(1, 1), Arc::new(song("One")));
        assert_eq!(
            stage_plays(&s, &shown),
            vec![Play::Live {
                key: key(1, 1),
                song: song_digest(&song("One")),
            }]
        );
    }

    fn multi() -> (RoomState, Shown) {
        let mut s = live();
        go(&mut s, 0, Intent::SetMode(ModeKind::Multi));
        let title = "Dusk".into();
        let enqueue = Intent::Enqueue {
            title,
            duration_ms: None,
        };
        go(&mut s, 2, enqueue);
        go(&mut s, 2, Intent::TakeStage(key(2, SourceId::QUEUE.0)));
        publish(&mut s, 2, SourceId::QUEUE.0, SourceKind::File);
        let mut shown = Shown::new();
        shown.insert(key(1, 1), Arc::new(song("One")));
        (s, shown)
    }

    #[test]
    fn every_seat_has_a_play_and_a_love_for_any_of_them_is_forwarded() {
        let (s, shown) = multi();
        assert_eq!(s.stage.len(), 2);
        let now = stage_plays(&s, &shown);
        let (live, queued) = (now[0], now[1]);
        assert_eq!(
            live,
            Play::Live {
                key: key(1, 1),
                song: song_digest(&song("One"))
            }
        );
        assert_eq!(
            queued,
            Play::Queued {
                entry: s.queue[0].id
            }
        );
        let mut loves = Loves::default();
        assert_eq!(loves.take(&s, &now, m(2), live), Some(m(1)), "the share");
        assert_eq!(loves.take(&s, &now, m(1), queued), Some(m(2)), "the queue");
        assert_eq!(loves.take(&s, &now, m(1), live), None, "own play");
        let gone = [queued];
        assert_eq!(loves.take(&s, &gone, m(0), live), None, "not on a seat");

        let toast = Loves::default().heard(&s, &shown, m(1), m(0), live);
        assert_eq!(
            toast,
            Some(Loved {
                name: "m0".into(),
                title: "One".into()
            })
        );
    }

    #[test]
    fn a_flag_is_on_while_the_word_names_a_play_on_any_seat() {
        let (mut s, shown) = multi();
        let now = stage_plays(&s, &shown);
        let mut fans = Fans::default();
        fans.follow(&mut s, &now);
        assert!(fans.set(&mut s, &now, m(0), Some(now[1])));
        assert!(fans.set(&mut s, &now, m(2), Some(now[0])));
        assert_eq!(flags(&s), vec![0, 2]);
        let seat = |s: &RoomState, i| s.members[&m(i)].loves_seat;
        assert_eq!(seat(&s, 0), Some(key(2, SourceId::QUEUE.0)));
        assert_eq!(seat(&s, 2), Some(key(1, 1)));
        let epoch = s.epoch;
        assert!(
            fans.set(&mut s, &now, m(2), Some(now[1])),
            "the same flag on another seat"
        );
        assert_eq!(
            (flags(&s), seat(&s, 2)),
            (vec![0, 2], Some(key(2, SourceId::QUEUE.0)))
        );
        assert_eq!(s.epoch, epoch + 1);
        assert!(fans.set(&mut s, &now, m(2), Some(now[0])));
        let queue_only = &now[1..];
        assert!(
            fans.follow(&mut s, queue_only),
            "the share's song left the stage"
        );
        assert_eq!(flags(&s), vec![0]);
        assert_eq!(seat(&s, 2), None);
    }

    fn flags(s: &RoomState) -> Vec<u8> {
        s.members
            .iter()
            .filter(|(_, m)| m.loves_current)
            .map(|(i, _)| i.0)
            .collect()
    }

    #[test]
    fn a_flag_is_set_for_the_play_on_stage_and_cleared_when_it_changes() {
        let mut s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let mut fans = Fans::default();
        let epoch = s.epoch;
        assert!(fans.set(&mut s, &plays(now), m(2), now));
        assert!(
            fans.set(&mut s, &plays(now), m(1), now),
            "the owner may love its own song"
        );
        assert_eq!(flags(&s), [1, 2]);
        assert_eq!(s.epoch, epoch + 2);
        assert!(!fans.set(&mut s, &plays(now), m(2), now), "no change");
        assert!(!fans.follow(&mut s, &plays(now)), "the same play");

        // A flag for a song no longer on stage is dropped, and the next song clears every flag.
        let two = song("Two");
        let next = current_play(&s, Some(&two));
        assert!(!fans.set(&mut s, &plays(next), m(0), now));
        assert!(flags(&s).is_empty());
        assert_eq!(s.epoch, epoch + 3, "one bump for clearing both");
        assert!(fans.set(&mut s, &plays(next), m(0), next));
        assert!(fans.follow(&mut s, &plays(None)), "nothing on stage");
        assert!(flags(&s).is_empty());
        assert!(!fans.follow(&mut s, &plays(None)));
    }

    #[test]
    fn a_flag_needs_a_member_and_changes_at_most_a_few_times_per_play() {
        let mut s = queued();
        let now = current_play(&s, None);
        let mut fans = Fans::default();
        assert!(!fans.set(&mut s, &plays(now), m(9), now), "not in the room");
        let mut changes = 0;
        for i in 0..10 {
            let named = (i % 2 == 0).then_some(now.unwrap());
            changes += usize::from(fans.set(&mut s, &plays(now), m(2), named));
        }
        assert_eq!(changes, usize::from(MAX_FLAG_CHANGES));
        assert!(flags(&s).is_empty(), "the last change it got was off");
        // Clearing needs no play on stage, and a new play gives a member its changes back.
        let mut q = queued();
        let mut fans = Fans::default();
        assert!(!fans.set(&mut q, &plays(now), m(2), None), "already off");
        let other = Some(Play::Queued { entry: 99 });
        fans.follow(&mut q, &plays(other));
        assert!(fans.set(&mut q, &plays(other), m(2), other));
        assert!(
            fans.set(&mut q, &plays(other), m(2), None),
            "off, whatever is on stage"
        );
    }

    #[test]
    fn a_member_who_leaves_takes_its_flag_along() {
        let mut s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let mut fans = Fans::default();
        assert!(fans.set(&mut s, &plays(now), m(2), now));
        leave(&mut s, m(2));
        assert!(flags(&s).is_empty());
    }

    #[test]
    fn a_member_who_takes_the_index_of_one_who_left_has_its_own_changes() {
        let mut s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let mut fans = Fans::default();
        for i in 0..MAX_FLAG_CHANGES {
            fans.set(
                &mut s,
                &plays(now),
                m(2),
                (i % 2 == 0).then_some(now.unwrap()),
            );
        }
        assert!(!fans.set(&mut s, &plays(now), m(2), now), "out of changes");
        leave(&mut s, m(2));
        let newcomer = join(&mut s, PeerId([7; 32]), "m7".into(), PeerAddr::default()).unwrap();
        assert_eq!(newcomer, m(2));
        assert!(fans.set(&mut s, &plays(now), m(2), now));
        assert_eq!(flags(&s), [2]);
        // The member who left comes back within the play with no changes left.
        let back = join(&mut s, PeerId([2; 32]), "m2".into(), PeerAddr::default()).unwrap();
        assert!(
            !fans.set(&mut s, &plays(now), back, now),
            "leaving refills nothing"
        );
        assert_eq!(flags(&s), [2]);
    }

    #[test]
    fn a_member_who_stays_keeps_its_count_while_devices_come_and_go() {
        let mut s = live();
        let one = song("One");
        let now = current_play(&s, Some(&one));
        let mut fans = Fans::default();
        for i in 0..MAX_FLAG_CHANGES {
            fans.set(
                &mut s,
                &plays(now),
                m(2),
                (i % 2 == 0).then_some(now.unwrap()),
            );
        }
        for n in 0..4 * MAX_CHANGE_COUNTS as u16 {
            let mut peer = [9; 32];
            peer[..2].copy_from_slice(&n.to_le_bytes());
            let idx = join(&mut s, PeerId(peer), "visitor".into(), PeerAddr::default()).unwrap();
            assert!(
                fans.set(&mut s, &plays(now), idx, now),
                "device {n} turns its flag on"
            );
            leave(&mut s, idx);
        }
        assert!(
            !fans.set(&mut s, &plays(now), m(2), now),
            "a member who stays keeps its count"
        );
    }

    #[test]
    fn a_member_who_left_gets_its_changes_back_only_after_64_other_devices_changed_theirs() {
        // The number the docs give, so a change to `MAX_CHANGE_COUNTS` changes them too.
        for others in [63, 64] {
            let mut s = live();
            let now = current_play(&s, Some(&song("One")));
            let mut fans = Fans::default();
            let x = PeerId([7; 32]);
            let idx = join(&mut s, x, "x".into(), PeerAddr::default()).unwrap();
            for i in 0..MAX_FLAG_CHANGES {
                let word = (i % 2 == 0).then_some(now.unwrap());
                assert!(fans.set(&mut s, &plays(now), idx, word), "change {i}");
            }
            assert!(
                !fans.set(&mut s, &plays(now), idx, now),
                "x used its changes"
            );
            leave(&mut s, idx);
            for n in 0..others as u16 {
                let mut peer = [9; 32];
                peer[..2].copy_from_slice(&n.to_le_bytes());
                let idx =
                    join(&mut s, PeerId(peer), "visitor".into(), PeerAddr::default()).unwrap();
                assert!(fans.set(&mut s, &plays(now), idx, now), "device {n}");
                leave(&mut s, idx);
            }
            let idx = join(&mut s, x, "x".into(), PeerAddr::default()).unwrap();
            assert_eq!(
                fans.set(&mut s, &plays(now), idx, now),
                others >= 64,
                "x back after {others} other devices changed their flags"
            );
        }
    }

    #[test]
    fn a_new_host_replaces_the_flags_it_inherited() {
        // The state as a new host takes it: flags on, and no song on stage yet, or one.
        let one = song("One");
        for shown in [None, Some(&one)] {
            let mut s = live();
            for i in [1, 2] {
                s.members.get_mut(&m(i)).unwrap().loves_current = true;
            }
            let epoch = s.epoch;
            let now = current_play(&s, shown);
            let mut fans = Fans::default();
            assert!(fans.follow(&mut s, &plays(now)), "{shown:?}");
            assert!(flags(&s).is_empty(), "{shown:?}");
            assert_eq!(s.epoch, epoch + 1);
            assert!(!fans.follow(&mut s, &plays(now)));
        }
    }

    #[test]
    fn a_word_waits_for_its_play_and_holds_while_the_member_stays() {
        let mut s = live();
        let one = song("One");
        let play = current_play(&s, Some(&one));
        let other = Some(Play::Queued { entry: 99 });
        let mut fans = Fans::default();
        // Said before the host shows the song, as after a host change.
        assert!(!fans.set(&mut s, &plays(None), m(2), play));
        assert!(flags(&s).is_empty());
        assert!(fans.follow(&mut s, &plays(play)), "the song lands");
        assert_eq!(flags(&s), [2]);
        // Another play clears it, and the song coming back brings it back.
        assert!(fans.follow(&mut s, &plays(other)));
        assert!(flags(&s).is_empty());
        assert!(fans.follow(&mut s, &plays(play)));
        assert_eq!(flags(&s), [2]);
        // A word for another play is no longer a word for this one.
        assert!(fans.set(&mut s, &plays(play), m(2), other));
        assert!(flags(&s).is_empty());
        assert!(fans.follow(&mut s, &plays(other)));
        assert_eq!(flags(&s), [2]);
        // None takes the word back.
        assert!(fans.set(&mut s, &plays(other), m(2), None));
        fans.follow(&mut s, &plays(play));
        assert!(!fans.follow(&mut s, &plays(other)));
        assert!(flags(&s).is_empty());
        // A member who leaves takes its word along by the next play, even when it comes back.
        assert!(fans.set(&mut s, &plays(other), m(1), other));
        let peer = s.members[&m(1)].peer;
        leave(&mut s, m(1));
        fans.follow(&mut s, &plays(play));
        join(&mut s, peer, "m1".into(), PeerAddr::default()).unwrap();
        assert!(!fans.follow(&mut s, &plays(other)));
        assert!(flags(&s).is_empty());
    }
}
