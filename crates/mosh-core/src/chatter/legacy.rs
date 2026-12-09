//! #159's quipper as it was before temperaments, kept for tests only: `Chatter` levels with their
//! own knobs and an unweighted draw. `Quipper` with `Temperament::from_chatter` must decide
//! exactly as this does.

use std::collections::VecDeque;

use super::{
    AUTO_GAP_MS, AUTO_MEMBER_EVERY_MS, BUBBLE_MS, Chatter, Cue, Fit, Line, MemberIdx, Quip,
    REPLIES, Reply, Said, Say, after,
};

const RECENT: usize = 64;

fn own_every_ms(c: Chatter) -> u64 {
    match c {
        Chatter::Off => u64::MAX,
        Chatter::Rare => 300_000,
        Chatter::Lively => AUTO_MEMBER_EVERY_MS,
    }
}

fn cue_odds(c: Chatter, cue: Cue) -> u32 {
    match (c, cue.starts_song()) {
        (Chatter::Off, _) => 0,
        (Chatter::Rare, true) => 300,
        (Chatter::Rare, false) => 120,
        (Chatter::Lively, true) => 600,
        (Chatter::Lively, false) => 300,
    }
}

fn reply_odds(c: Chatter) -> u32 {
    match c {
        Chatter::Off => 0,
        Chatter::Rare => 200,
        Chatter::Lively => 450,
    }
}

#[derive(Debug, Default)]
pub struct Legacy {
    asked_ms: Option<u64>,
    mine_ms: Option<u64>,
    room_ms: Option<u64>,
    recent: VecDeque<Line>,
    last: Option<Line>,
}

impl Legacy {
    pub fn heard(&mut self, me: MemberIdx, said: &Said, now_ms: u64) {
        if said.say.is_automatic() {
            self.room_ms = Some(now_ms);
            if said.from == me {
                self.mine_ms = self.mine_ms.max(Some(now_ms));
            }
        }
        let line = match &said.say {
            Say::Quip(q) => Line::Quip(q.cue, q.line),
            Say::Reply(r) => Line::Reply(r.line),
            Say::Typed(_) | Say::React(_) => return,
        };
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(line);
        if said.from == me {
            self.last = Some(line);
        }
    }

    fn pick(&self, pool: &[Line], draw: u32) -> Option<Line> {
        let fresh: Vec<Line> = pool
            .iter()
            .filter(|l| !self.recent.contains(l))
            .copied()
            .collect();
        if !fresh.is_empty() {
            return Some(fresh[draw as usize % fresh.len()]);
        }
        pool.iter()
            .filter(|l| Some(**l) != self.last)
            .min_by_key(|l| self.recent.iter().rposition(|r| r == *l))
            .copied()
    }

    pub fn cue(&mut self, level: Chatter, cue: Cue, now_ms: u64, roll: u32) -> Option<Quip> {
        let own = own_every_ms(level);
        let may = level != Chatter::Off
            && after(self.asked_ms, own, now_ms)
            && after(self.mine_ms, own, now_ms)
            && after(self.room_ms, AUTO_GAP_MS, now_ms);
        if !may || roll % 1000 >= cue_odds(level, cue) {
            return None;
        }
        let pool: Vec<Line> = (0..cue.lines().len())
            .map(|i| Line::Quip(cue, i as u8))
            .collect();
        let Some(Line::Quip(_, line)) = self.pick(&pool, roll / 1000) else {
            return None;
        };
        let quip = Quip::new(cue, line)?;
        self.asked_ms = Some(now_ms);
        Some(quip)
    }

    pub fn answer(
        &mut self,
        level: Chatter,
        me: MemberIdx,
        said: &Said,
        now_ms: u64,
        roll: u32,
    ) -> Option<(u64, Reply)> {
        let fits = match &said.say {
            Say::Typed(_) => None,
            Say::Quip(q) => Some(q.cue()),
            Say::Reply(_) | Say::React(_) => return None,
        };
        if said.from == me || roll % 1000 >= reply_odds(level) {
            return None;
        }
        let send_ms = now_ms + BUBBLE_MS + 300 + u64::from((roll / 1000) % 1500);
        let starts = fits.is_none();
        let free = level != Chatter::Off
            && after(self.mine_ms, own_every_ms(level), send_ms)
            && (!starts || after(self.room_ms, AUTO_GAP_MS, send_ms));
        if !free {
            return None;
        }
        let draw = roll / 1_500_000;
        let pool = |any: bool| -> Vec<Line> {
            (0..REPLIES.len())
                .filter(|&i| {
                    let fit = REPLIES[i].0;
                    (fit == Fit::Any) == any && fit.suits(fits)
                })
                .map(|i| Line::Reply(i as u16))
                .collect()
        };
        let made = pool(false);
        let pool = if draw % 3 == 2 || made.is_empty() {
            pool(true)
        } else {
            made
        };
        let Some(Line::Reply(line)) = self.pick(&pool, draw / 3) else {
            return None;
        };
        let reply = Reply::new(said.id, line)?;
        self.mine_ms = Some(send_ms);
        Some((send_ms, reply))
    }
}
