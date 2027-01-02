//! Latency to the host: how long after the host sends audio a member hears it. The host reads
//! each guest's network round trip, each guest says its own buffer and output delay, and the host
//! sends everyone the table. The figure is half the round trip (the way out) plus the member's own
//! delay, or the network half alone for a member that reports none. Pure: no clock.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ids::MemberIdx;
use crate::wire::MAX_MEMBERS;

/// The host reads the round trips, and members report their own delay, this often.
pub const EVERY_MS: u64 = 2_000;
/// No figure on the wire is over this. Senders clamp to it and a receiver refuses more.
pub const MAX_MS: u16 = 10_000;
/// A room's own delay: the 200 ms buffer target and about 50 ms of output. Past it, a member
/// that hears the audio late is behind.
pub const FLOOR_MS: u16 = 250;
/// A figure this far past the floor (or from zero, for the network alone) is good.
pub const GOOD_MS: u16 = 100;
/// A figure this far past the floor is fair. Beyond it is poor.
pub const FAIR_MS: u16 = 350;
/// A figure keeps the level it showed until it is this far across an edge, so one that wobbles
/// on an edge keeps its color.
pub const HOLD_MS: u16 = 20;
/// No stream's buffer target is over this: the jitter buffer holds 64 packets of 20 ms.
pub const MAX_TARGET_MS: u16 = 1_200;
/// The most the room's figures add to what a sharer hears of its own share, so a broken figure
/// never puts it far behind.
pub const MAX_EXTRA_MS: u16 = 500;
/// The least and the most [`tail_ms`] says: the default buffer and its margin, and a bound, so a
/// broken figure never stalls the queue.
pub const MIN_TAIL_MS: u16 = 250;
pub const MAX_TAIL_MS: u16 = 1_500;
/// What the wait adds to the latest listener's own delay, for what its network path wobbles.
const TAIL_MARGIN_MS: u16 = 50;

/// How much of each stream this member buffers before it plays: its own trade of delay against
/// dropouts, in Settings under Network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Buffer {
    Low,
    #[default]
    Balanced,
    Smooth,
}

impl Buffer {
    /// The base buffer target.
    pub fn ms(self) -> u16 {
        match self {
            Buffer::Low => 120,
            Buffer::Balanced => 200,
            Buffer::Smooth => 350,
        }
    }

    /// The target of a stream that waits `extra_ms` for the room (0 for a listener) and that its
    /// listener moved by `nudge_ms`. Never under the base, so a negative nudge only takes back
    /// extra, and never over [`MAX_TARGET_MS`].
    pub fn target_ms(self, extra_ms: u16, nudge_ms: i16) -> u16 {
        let asked = i32::from(self.ms()) + i32::from(extra_ms) + i32::from(nudge_ms);
        asked.clamp(i32::from(self.ms()), i32::from(MAX_TARGET_MS)) as u16
    }
}

/// What the host knows of one member: the network round trip it measured, and the member's own
/// buffer and output delay when it reports one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delay {
    pub rtt_ms: u16,
    pub own_ms: Option<u16>,
}

/// How long a member takes to hear the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// The network's way out plus the member's own delay: what the ears get.
    Ears(u16),
    /// The network's way out alone, for a member that reports no own delay.
    Network(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    Good,
    Fair,
    Poor,
}

impl Level {
    /// The app's and the CLI's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Level::Good => "good",
            Level::Fair => "fair",
            Level::Poor => "poor",
        }
    }
}

impl Delay {
    /// The way out: half the round trip, rounded up.
    pub fn one_way_ms(self) -> u16 {
        self.rtt_ms.div_ceil(2)
    }

    pub fn heard(self) -> Heard {
        let way = self.one_way_ms();
        match self.own_ms {
            Some(own) => Heard::Ears(way.saturating_add(own)),
            None => Heard::Network(way),
        }
    }
}

impl Heard {
    pub fn ms(self) -> u16 {
        match self {
            Heard::Ears(ms) | Heard::Network(ms) => ms,
        }
    }

    /// Ears are judged past the room's own delay, the network from zero.
    pub fn level(self) -> Level {
        let past = self.past();
        if past <= GOOD_MS {
            Level::Good
        } else if past <= FAIR_MS {
            Level::Fair
        } else {
            Level::Poor
        }
    }

    /// The level after `last`, the one this member showed: `last` until the figure is
    /// [`HOLD_MS`] across one of its edges.
    pub fn level_after(self, last: Option<Level>) -> Level {
        let past = self.past();
        match last {
            Some(Level::Good) if past <= GOOD_MS + HOLD_MS => Level::Good,
            Some(Level::Fair) if past + HOLD_MS > GOOD_MS && past <= FAIR_MS + HOLD_MS => {
                Level::Fair
            }
            Some(Level::Poor) if past + HOLD_MS > FAIR_MS => Level::Poor,
            _ => self.level(),
        }
    }

    fn past(self) -> u16 {
        match self {
            Heard::Ears(ms) => ms.saturating_sub(FLOOR_MS),
            Heard::Network(ms) => ms,
        }
    }
}

/// The host's record of each guest's round trip and own delay. Each host starts its own: guests
/// report their own delay again every [`EVERY_MS`].
#[derive(Debug, Default)]
pub struct Board {
    rows: BTreeMap<MemberIdx, Row>,
}

#[derive(Debug, Default)]
struct Row {
    rtt_ms: Option<u16>,
    own_ms: Option<u16>,
}

impl Board {
    /// Member `who`'s network round trip, in ms. `who` comes from the connection.
    pub fn rtt(&mut self, who: MemberIdx, ms: u16) {
        self.rows.entry(who).or_default().rtt_ms = Some(ms.min(MAX_MS));
    }

    /// Member `who` says its own buffer and output delay, in ms. `who` comes from the connection.
    pub fn own(&mut self, who: MemberIdx, ms: u16) {
        self.rows.entry(who).or_default().own_ms = Some(ms.min(MAX_MS));
    }

    /// Member `who` left or dropped.
    pub fn leave(&mut self, who: MemberIdx) {
        self.rows.remove(&who);
    }

    /// The table to send, in member order. A member with no round trip yet has no row.
    pub fn table(&self) -> Vec<(MemberIdx, Delay)> {
        self.rows
            .iter()
            .filter_map(|(who, row)| {
                Some((
                    *who,
                    Delay {
                        rtt_ms: row.rtt_ms?,
                        own_ms: row.own_ms,
                    },
                ))
            })
            .collect()
    }
}

/// How long after `me` sends its share the middle one of the other members hears it. A guest's
/// share goes to the host first, which has no row: its own delay is taken as [`FLOOR_MS`]. `None`
/// while the table does not say.
fn room_hears_ms(table: &[(MemberIdx, Delay)], me: MemberIdx, hosts: bool) -> Option<u16> {
    let to_host = if hosts {
        0
    } else {
        table.iter().find(|(who, _)| *who == me)?.1.one_way_ms()
    };
    let mut heard: Vec<u16> = table
        .iter()
        .filter(|(who, _)| *who != me)
        .filter_map(|(_, d)| match d.heard() {
            Heard::Ears(ms) => Some(ms),
            Heard::Network(_) => None,
        })
        .chain((!hosts).then_some(FLOOR_MS))
        .map(|ms| ms.saturating_add(to_host))
        .collect();
    heard.sort_unstable();
    let upper = *heard.get(heard.len() / 2)?;
    Some(heard[(heard.len() - 1) / 2].midpoint(upper))
}

/// How much longer than `natural_ms` a sharer that hears its own share with the room waits for
/// it, so it hears it when the middle friend does. `natural_ms` is its own buffer target and
/// output delay. It must hold neither this figure nor how far a buffer stands off its target, or
/// the rule feeds on itself. `last` is what this returned before, 0 at first. It stays while the
/// table is empty, as after a host change, and while the change is under [`HOLD_MS`].
pub fn extra_ms(
    table: &[(MemberIdx, Delay)],
    me: MemberIdx,
    hosts: bool,
    natural_ms: u16,
    last: u16,
) -> u16 {
    let Some(heard) = room_hears_ms(table, me, hosts) else {
        return last;
    };
    let extra = heard.saturating_sub(natural_ms).min(MAX_EXTRA_MS);
    if extra.abs_diff(last) < HOLD_MS {
        last
    } else {
        extra
    }
}

/// How long after the last frame of a queued track its owner ends it, so that the latest listener
/// has played it out before the stage moves. `mine` is the owner's own delay, as an owner that
/// hosts has no row. A member that reports no own delay counts for nothing.
pub fn tail_ms(table: &[(MemberIdx, Delay)], mine: Option<u16>) -> u16 {
    let owns = table.iter().filter_map(|(_, d)| d.own_ms).chain(mine);
    let latest = owns.max().unwrap_or(0);
    latest
        .saturating_add(TAIL_MARGIN_MS)
        .clamp(MIN_TAIL_MS, MAX_TAIL_MS)
}

/// Whether a table from a peer is within the limits: at most [`MAX_MEMBERS`] rows, members that
/// can exist in strictly ascending order, and no figure over [`MAX_MS`].
pub fn check(table: &[(MemberIdx, Delay)]) -> Result<(), &'static str> {
    if table.len() > MAX_MEMBERS {
        return Err("too many delays");
    }
    let mut last = None;
    for (who, delay) in table {
        if usize::from(who.0) >= MAX_MEMBERS || last.is_some_and(|l| l >= who.0) {
            return Err("delays out of order");
        }
        last = Some(who.0);
        if delay.rtt_ms > MAX_MS || delay.own_ms.is_some_and(|o| o > MAX_MS) {
            return Err("delay too large");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playout::DriftController;
    use crate::wire::SAMPLE_RATE;

    fn m(i: u8) -> MemberIdx {
        MemberIdx(i)
    }

    fn d(rtt_ms: u16, own_ms: Option<u16>) -> Delay {
        Delay { rtt_ms, own_ms }
    }

    #[test]
    fn ears_are_judged_past_the_floor_and_the_network_from_zero() {
        let ears = |past: u16| Heard::Ears(FLOOR_MS + past).level();
        assert_eq!(ears(0), Level::Good);
        assert_eq!(ears(GOOD_MS), Level::Good);
        assert_eq!(ears(GOOD_MS + 1), Level::Fair);
        assert_eq!(ears(FAIR_MS), Level::Fair);
        assert_eq!(ears(FAIR_MS + 1), Level::Poor);
        assert_eq!(Heard::Ears(0).level(), Level::Good, "under the floor");
        let net = |ms: u16| Heard::Network(ms).level();
        assert_eq!(net(0), Level::Good);
        assert_eq!(net(GOOD_MS), Level::Good);
        assert_eq!(net(GOOD_MS + 1), Level::Fair);
        assert_eq!(net(FAIR_MS), Level::Fair);
        assert_eq!(net(FAIR_MS + 1), Level::Poor);
    }

    #[test]
    fn a_level_has_its_name() {
        let names = [Level::Good, Level::Fair, Level::Poor].map(Level::name);
        assert_eq!(names, ["good", "fair", "poor"]);
    }

    #[test]
    fn a_level_holds_until_the_figure_is_well_across_an_edge() {
        let fair = Some(Level::Fair);
        // 600 ms to hear is the edge between fair and poor.
        assert_eq!(Heard::Ears(605).level(), Level::Poor);
        assert_eq!(Heard::Ears(605).level_after(fair), Level::Fair);
        assert_eq!(Heard::Ears(620).level_after(fair), Level::Fair);
        assert_eq!(Heard::Ears(621).level_after(fair), Level::Poor);
        assert_eq!(Heard::Ears(595).level_after(Some(Level::Poor)), Level::Poor);
        assert_eq!(Heard::Ears(580).level_after(Some(Level::Poor)), Level::Fair);
        // 350 ms is the edge between good and fair.
        assert_eq!(Heard::Ears(345).level_after(fair), Level::Fair);
        assert_eq!(Heard::Ears(330).level_after(fair), Level::Good);
        assert_eq!(Heard::Ears(370).level_after(Some(Level::Good)), Level::Good);
        assert_eq!(Heard::Ears(371).level_after(Some(Level::Good)), Level::Fair);
        // A jump past both edges, and a first figure, take the plain level.
        assert_eq!(Heard::Ears(900).level_after(Some(Level::Good)), Level::Poor);
        assert_eq!(Heard::Network(110).level_after(None), Level::Fair);
        assert_eq!(
            Heard::Network(110).level_after(Some(Level::Good)),
            Level::Good
        );
    }

    #[test]
    fn what_is_heard_adds_the_way_out_to_the_own_delay() {
        assert_eq!(d(40, Some(260)).heard(), Heard::Ears(280));
        assert_eq!(d(41, Some(260)).heard(), Heard::Ears(281), "rounds up");
        assert_eq!(d(40, None).heard(), Heard::Network(20));
        assert_eq!(d(40, None).one_way_ms(), 20);
        assert_eq!(d(0, None).heard(), Heard::Network(0));
        assert_eq!(d(u16::MAX, Some(u16::MAX)).heard(), Heard::Ears(u16::MAX));
        assert_eq!(d(40, Some(260)).heard().ms(), 280);
        assert_eq!(d(40, None).heard().ms(), 20);
    }

    #[test]
    fn the_board_lists_a_member_once_it_has_a_round_trip() {
        let mut b = Board::default();
        b.own(m(2), 250);
        assert_eq!(b.table(), vec![], "no round trip yet");
        b.rtt(m(2), 30);
        assert_eq!(b.table(), vec![(m(2), d(30, Some(250)))]);
        b.rtt(m(1), 10);
        assert_eq!(
            b.table(),
            vec![(m(1), d(10, None)), (m(2), d(30, Some(250)))],
            "in member order"
        );
        b.rtt(m(1), 12);
        assert_eq!(b.table()[0], (m(1), d(12, None)));
        b.leave(m(2));
        assert_eq!(b.table(), vec![(m(1), d(12, None))]);
        b.leave(m(1));
        assert_eq!(b.table(), vec![]);
    }

    #[test]
    fn the_board_clamps_to_the_wire_limit() {
        let mut b = Board::default();
        b.rtt(m(1), u16::MAX);
        b.own(m(1), u16::MAX);
        assert_eq!(b.table(), vec![(m(1), d(MAX_MS, Some(MAX_MS)))]);
        assert_eq!(check(&b.table()), Ok(()));
    }

    #[test]
    fn a_table_outside_the_limits_is_refused() {
        let row = |i: u8| (m(i), d(1, Some(1)));
        assert_eq!(check(&[]), Ok(()));
        assert_eq!(check(&[row(0), row(3), row(15)]), Ok(()));
        let full: Vec<_> = (0..MAX_MEMBERS as u8).map(row).collect();
        assert_eq!(check(&full), Ok(()));
        let long: Vec<_> = (0..=MAX_MEMBERS as u8).map(row).collect();
        assert!(check(&long).is_err());
        assert!(check(&[row(2), row(1)]).is_err(), "unsorted");
        assert!(check(&[row(1), row(1)]).is_err(), "duplicate");
        assert!(check(&[row(MAX_MEMBERS as u8)]).is_err(), "no such member");
        assert!(check(&[(m(1), d(MAX_MS + 1, None))]).is_err());
        assert!(check(&[(m(1), d(1, Some(MAX_MS + 1)))]).is_err());
        assert_eq!(check(&[(m(1), d(MAX_MS, Some(MAX_MS)))]), Ok(()));
    }

    /// The extra for a fresh rule, a base of 200 ms and 50 ms of output.
    fn extra(table: &[(MemberIdx, Delay)], me: u8, hosts: bool) -> u16 {
        extra_ms(table, m(me), hosts, 250, 0)
    }

    #[test]
    fn a_host_waits_for_the_middle_guest() {
        let guests = |owns: &[Option<u16>]| -> Vec<_> {
            (1..)
                .zip(owns)
                .map(|(i, own)| (m(i), d(40, *own)))
                .collect()
        };
        for (owns, want) in [
            (&[][..], 0),
            (&[Some(330)], 100),
            (&[Some(330), Some(430)], 150),
            (&[Some(330), Some(1_500), Some(350)], 120),
            // A guest that reports no own delay does not count, alone or with others.
            (&[None], 0),
            (&[Some(330), None], 100),
            (&[Some(200)], 0),
            (&[Some(5_000)], MAX_EXTRA_MS),
            (&[Some(MAX_MS), Some(MAX_MS)], MAX_EXTRA_MS),
        ] {
            assert_eq!(extra(&guests(owns), 0, true), want, "{owns:?}");
        }
    }

    #[test]
    fn a_guest_waits_for_the_middle_of_the_host_and_the_other_guests() {
        let me = (m(1), d(60, Some(900)));
        for (others, want) in [
            // 30 ms to the host, which hears it a floor later. My own row's delay never counts.
            (&[][..], 30),
            (&[(m(2), d(40, Some(380)))], (30 + (250 + 400) / 2) - 250),
            (
                &[(m(2), d(40, Some(380))), (m(3), d(100, Some(450)))],
                30 + 20 + 380 - 250,
            ),
            (&[(m(2), d(40, None))], 30),
        ] {
            let table = [&[me], others].concat();
            assert_eq!(extra(&table, 1, false), want, "{others:?}");
        }
        // Without my own row the way to the host is unknown.
        assert_eq!(extra(&[(m(2), d(40, Some(900)))], 1, false), 0);
    }

    #[test]
    fn the_extra_holds_without_a_figure_and_through_a_wobble() {
        let at = |own, last| extra_ms(&[(m(1), d(0, Some(own)))], m(0), true, 250, last);
        assert_eq!(at(370, 0), 120);
        assert_eq!(at(389, 120), 120);
        assert_eq!(at(351, 120), 120);
        assert_eq!(at(390, 120), 140);
        assert_eq!(at(350, 120), 100);
        assert_eq!(extra_ms(&[], m(0), true, 250, 120), 120, "no rows");
        assert_eq!(extra_ms(&[], m(1), false, 250, 120), 120, "no rows");
    }

    #[test]
    fn a_nudge_moves_the_extra_and_stops_at_the_floor() {
        for (buffer, extra, nudge, want) in [
            (Buffer::Balanced, 120, 0, 320),
            (Buffer::Balanced, 120, 400, 720),
            (Buffer::Balanced, 120, -50, 270),
            (Buffer::Balanced, 120, 10, 330), // a step under the hold
            (Buffer::Balanced, 40, -100, 200),
            (Buffer::Low, 120, -50, 190),
            (Buffer::Smooth, 120, -50, 420),
            // A listener waits for no one, so only a positive nudge moves it.
            (Buffer::Low, 0, 200, 320),
            (Buffer::Low, 0, -100, 120),
            (Buffer::Balanced, 0, 200, 400),
            (Buffer::Balanced, 0, -100, 200),
            (Buffer::Smooth, 0, 400, 750),
            (Buffer::Smooth, 0, -100, 350),
            // 1250 ms asked.
            (Buffer::Smooth, MAX_EXTRA_MS, 400, MAX_TARGET_MS),
        ] {
            let got = buffer.target_ms(extra, nudge);
            assert_eq!(got, want, "{buffer:?} {extra} {nudge}");
        }
    }

    #[test]
    fn the_tail_waits_for_the_latest_listener_within_its_bounds() {
        for (owns, mine, want) in [
            (&[][..], None, MIN_TAIL_MS),
            (&[None], None, MIN_TAIL_MS),
            (&[Some(120)], Some(120), MIN_TAIL_MS),
            (&[Some(200)], None, 250),
            (&[Some(201)], None, 251),
            // The latest counts, wherever it stands, and a silent member does not.
            (&[Some(550), Some(200), None], None, 600),
            (&[Some(200), None, Some(550)], Some(400), 600),
            // The owner itself is the latest, or the only one that says.
            (&[Some(200)], Some(550), 600),
            (&[], Some(350), 400),
            // Smooth and the largest nudge.
            (&[Some(Buffer::Smooth.target_ms(0, 400))], None, 800),
            (&[Some(1_450)], None, MAX_TAIL_MS),
            (&[Some(200), Some(MAX_MS)], None, MAX_TAIL_MS),
            (&[], Some(u16::MAX), MAX_TAIL_MS),
        ] {
            // The network's way is the same for the track and for the word that it ended.
            let table: Vec<_> = (1..)
                .zip(owns)
                .map(|(i, own)| (m(i), d(900, *own)))
                .collect();
            assert_eq!(tail_ms(&table, mine), want, "{owns:?} {mine:?}");
        }
    }

    /// The rule and the drift controller that carries it out, on a clock: a guest 120 ms later
    /// than the sharer, whose figure wobbles by 15 ms. The extra must settle there and not move
    /// again. The same loop with the monitor's own fill error in `natural`, the first draft's
    /// mistake, runs off: that shows the test can see it.
    #[test]
    fn the_rule_settles_with_the_drift_controller() {
        let run = |fed_back: bool| {
            let rate = f64::from(SAMPLE_RATE);
            let frames = |ms: u16| usize::from(ms) * SAMPLE_RATE as usize / 1_000;
            let mut drift = DriftController::new(frames(200), SAMPLE_RATE);
            let (mut fill, mut extra, mut moves) = (rate / 5.0, 0, vec![]);
            for block in 0..12_000u32 {
                if block % 200 == 0 {
                    let wobble = [0, 15, 7, 12][(block / 200 % 4) as usize];
                    let table = [(m(1), d(0, Some(370 + wobble)))];
                    let error = if fed_back { drift.error_ms() } else { 0.0 };
                    let natural = (250.0 + error).max(0.0) as u16;
                    let next = extra_ms(&table, m(0), true, natural, extra);
                    if next != extra {
                        moves.push((block / 100, next));
                        extra = next;
                        drift.retarget(frames(200 + extra));
                    }
                }
                let ratio = drift.update(fill as usize);
                fill += rate * DriftController::BLOCK_S * (1.0 - 1.0 / ratio);
            }
            (moves, fill * 1_000.0 / rate)
        };
        let (moves, fill) = run(false);
        println!("moves (s, ms): {moves:?}, fill {fill:.1} ms after 120 s");
        assert_eq!(moves, [(0, 120)]);
        assert!((fill - 320.0).abs() < 2.0, "{fill}");
        let (moves, _) = run(true);
        println!("with the fill error fed back: {moves:?}");
        assert!(moves.len() > 3, "{moves:?}");
    }
}
