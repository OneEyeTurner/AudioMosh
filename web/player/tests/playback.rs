//! What a listener hears, on a simulated clock: frames arrive by time and `render` is the sound card.

use mosh_player::{FRAME_LEN, GAIN_RAMP_MS, MIX_CEILING, Player, QUANTUM, Seat};

const RATE: f64 = 48_000.0;
const FRAME: usize = FRAME_LEN / 2;
const FRAME_S: f64 = FRAME as f64 / RATE;
const A: u32 = 0x0101;
const B: u32 = 0x0201;

fn seat(key: u32, level: u8) -> Seat {
    Seat { key, level }
}

fn flat(value: f32) -> [f32; FRAME_LEN] {
    [value; FRAME_LEN]
}

/// Frames that reach the player at their times. `at` says when frame `seq` arrives, in seconds,
/// or never. `pcm` says what it holds.
struct Feed<'a> {
    key: u32,
    next: u32,
    count: u32,
    at: Box<dyn Fn(u32) -> Option<f64> + 'a>,
    pcm: Box<dyn Fn(u32) -> [f32; FRAME_LEN] + 'a>,
}

impl<'a> Feed<'a> {
    fn steady(key: u32, seconds: f64, pcm: impl Fn(u32) -> [f32; FRAME_LEN] + 'a) -> Self {
        Self {
            key,
            next: 0,
            count: (seconds / FRAME_S) as u32,
            at: Box::new(|seq| Some(f64::from(seq) * FRAME_S)),
            pcm: Box::new(pcm),
        }
    }

    fn at(mut self, at: impl Fn(u32) -> Option<f64> + 'a) -> Self {
        self.at = Box::new(at);
        self
    }

    fn deliver(&mut self, player: &mut Player, now: f64) {
        while self.next < self.count {
            match (self.at)(self.next) {
                Some(t) if t > now => break,
                Some(_) => player.push(self.key, self.next, &(self.pcm)(self.next)),
                None => {}
            }
            self.next += 1;
        }
    }
}

/// Plays from sample `from` for `seconds` and returns the left channel.
fn play(player: &mut Player, feeds: &mut [Feed], from: &mut usize, seconds: f64) -> Vec<f32> {
    let end = *from + (seconds * RATE) as usize;
    let mut left = Vec::new();
    while *from < end {
        for feed in feeds.iter_mut() {
            feed.deliver(player, *from as f64 / RATE);
        }
        let out = player.render();
        left.extend_from_slice(&out[..QUANTUM]);
        *from += QUANTUM;
    }
    left
}

/// A frame whose first 48 samples mark its start and whose level names nothing else.
fn click(seq: u32) -> [f32; FRAME_LEN] {
    let mut pcm = [0.0; FRAME_LEN];
    if seq.is_multiple_of(25) {
        pcm[..96].fill(0.8);
    }
    pcm
}

/// The delay of each click heard, in ms: when it sounds minus when its frame arrived.
fn click_delays(left: &[f32], from: usize) -> Vec<(f64, f64)> {
    let every = 25.0 * FRAME_S;
    let mut delays = Vec::new();
    let mut quiet = 0;
    for (i, s) in left.iter().enumerate() {
        if s.abs() > 0.4 {
            if quiet > 4_800 {
                let heard = (from + i) as f64 / RATE;
                let sent = ((heard - 0.05) / every).floor() * every;
                delays.push((heard, (heard - sent) * 1000.0));
            }
            quiet = 0;
        } else {
            quiet += 1;
        }
    }
    delays
}

#[test]
fn a_steady_stream_settles_at_the_200_ms_target() {
    let mut player = Player::new();
    player.set_stage(&[seat(A, 100)]);
    let mut feeds = [Feed::steady(A, 20.0, click)];
    let left = play(&mut player, &mut feeds, &mut 0, 20.0);
    let settled: Vec<f64> = click_delays(&left, 0)
        .into_iter()
        .filter(|(t, _)| *t > 5.0)
        .map(|(_, d)| d)
        .collect();
    assert!(settled.len() > 25, "{settled:?}");
    assert!(
        settled.iter().all(|d| (d - 200.0).abs() <= 20.0),
        "{settled:?}"
    );
}

#[test]
fn a_600_ms_stall_and_its_burst_leave_the_delay_at_the_target() {
    let mut player = Player::new();
    player.set_stage(&[seat(A, 100)]);
    let stalled = |seq: u32| {
        let sent = f64::from(seq) * FRAME_S;
        Some(if (10.0..10.6).contains(&sent) {
            10.6
        } else {
            sent
        })
    };
    let mut feeds = [Feed::steady(A, 20.0, click).at(stalled)];
    let left = play(&mut player, &mut feeds, &mut 0, 20.0);
    let delays = click_delays(&left, 0);
    let after: Vec<(f64, f64)> = delays.into_iter().filter(|(t, _)| *t > 11.0).collect();
    assert!(after.len() > 14, "{after:?}");
    assert!(
        after.iter().all(|(_, d)| (d - 200.0).abs() <= 20.0),
        "{after:?}"
    );
    let stats = player.stats();
    assert_eq!(stats[3], 1.0, "one stall: {stats:?}");
    assert!(
        stats[2] > 0.0,
        "the burst's oldest frames were dropped: {stats:?}"
    );
}

#[test]
fn a_sender_clock_50_ppm_off_is_absorbed_for_10_minutes() {
    for ppm in [50.0, -50.0] {
        let mut player = Player::new();
        player.set_stage(&[seat(A, 100)]);
        let period = FRAME_S / (1.0 + ppm * 1e-6);
        let mut feeds =
            [Feed::steady(A, 600.0, |_| flat(0.25)).at(move |seq| Some(f64::from(seq) * period))];
        let mut from = 0;
        let start = play(&mut player, &mut feeds, &mut from, 1.0);
        assert!(start.iter().any(|s| *s > 0.2));
        for second in 1..599 {
            let left = play(&mut player, &mut feeds, &mut from, 1.0);
            assert!(
                left.iter().all(|s| (s - 0.25).abs() < 0.01),
                "{ppm} ppm: a gap at {second} s"
            );
            let [buffered, lost, late, stalls, error, _] = player.stats();
            assert_eq!(
                (lost, late, stalls),
                (0.0, 0.0, 0.0),
                "{ppm} ppm at {second} s"
            );
            if second > 60 {
                assert!(
                    (buffered - 200.0).abs() <= 25.0 && error.abs() < 5.0,
                    "{ppm} ppm at {second} s: {buffered} ms buffered, error {error} ms"
                );
            }
        }
    }
}

#[test]
fn two_seats_mix_at_their_levels_and_a_stream_off_stage_is_not_heard() {
    let mut player = Player::new();
    player.set_stage(&[seat(A, 100), seat(B, 50)]);
    let mut feeds = [
        Feed::steady(A, 3.0, |_| flat(0.2)),
        Feed::steady(B, 3.0, |_| flat(0.4)),
        Feed::steady(0x0301, 3.0, |_| flat(0.3)),
    ];
    let mut from = 0;
    play(&mut player, &mut feeds, &mut from, 1.0);
    let left = play(&mut player, &mut feeds, &mut from, 0.5);
    assert!(
        left.iter().all(|s| (s - 0.4).abs() < 0.001),
        "0.2 + 0.4 / 2"
    );

    player.set_stage(&[seat(A, 100)]);
    let left = play(&mut player, &mut feeds, &mut from, 0.5);
    let ramp = (RATE as u32 * GAIN_RAMP_MS / 1000) as usize;
    let steps = left.windows(2).map(|w| (w[1] - w[0]).abs());
    assert!(steps.fold(0.0, f32::max) < 0.001, "no click");
    let fading = left.iter().position(|s| *s < 0.399).unwrap();
    assert!(fading <= 480, "starts at the next block");
    let halfway = left[fading + ramp / 2];
    assert!(halfway > 0.28 && halfway < 0.32, "{halfway}");
    assert!(
        left[ramp + 480..].iter().all(|s| (s - 0.2).abs() < 0.001),
        "only the seat that stayed"
    );
}

#[test]
fn a_loud_mix_is_limited_and_the_volume_applies_last() {
    let mut player = Player::new();
    player.set_stage(&[seat(A, 100), seat(B, 100)]);
    player.set_volume(0.5);
    let mut feeds = [
        Feed::steady(A, 2.0, |_| flat(0.9)),
        Feed::steady(B, 2.0, |_| flat(0.9)),
    ];
    let mut from = 0;
    play(&mut player, &mut feeds, &mut from, 1.0);
    let left = play(&mut player, &mut feeds, &mut from, 0.5);
    let want = MIX_CEILING * 0.5;
    assert!(left.iter().all(|s| (s - want).abs() < 0.001), "{}", left[0]);
}

/// Each frame holds its own level, so the output says which frames played and in what order.
fn step(seq: u32) -> [f32; FRAME_LEN] {
    flat(0.1 + 0.01 * (seq % 50) as f32)
}

/// The sequence numbers heard, in order, each once.
fn heard(left: &[f32]) -> Vec<u32> {
    let mut seqs: Vec<u32> = Vec::new();
    for run in left.chunk_by(|a, b| (a - b).abs() < 0.001) {
        let level = run[run.len() / 2];
        if run.len() > FRAME / 2 && level > 0.05 {
            seqs.push(((level - 0.1) / 0.01).round() as u32);
        }
    }
    seqs
}

#[test]
fn reordered_frames_play_in_order_and_a_lost_one_is_concealed_and_counted() {
    let mut player = Player::new();
    player.set_stage(&[seat(A, 100)]);
    let at = |seq: u32| match seq {
        20 => Some(22.5 * FRAME_S),
        21 => Some(21.0 * FRAME_S),
        30 => None,
        s => Some(f64::from(s) * FRAME_S),
    };
    let mut pending = Vec::new();
    for seq in 0..45u32 {
        if let Some(t) = at(seq) {
            pending.push((t, seq));
        }
    }
    pending.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut left = Vec::new();
    let mut pending = pending.into_iter().peekable();
    for block in 0..(1.3 * RATE) as usize / QUANTUM {
        let now = (block * QUANTUM) as f64 / RATE;
        while let Some((_, seq)) = pending.next_if(|p| p.0 <= now) {
            player.push(A, seq, &step(seq));
        }
        left.extend_from_slice(&player.render()[..QUANTUM]);
    }
    let want: Vec<u32> = (0..45).filter(|s| *s != 30).collect();
    assert_eq!(heard(&left), want);
    let jumps = left
        .windows(2)
        .filter(|w| w[0] > 0.05 && w[1] < 0.01)
        .count();
    assert_eq!(
        jumps, 1,
        "only the end of the stream cuts; the loss fades out"
    );
    assert_eq!(player.stats()[1], 1.0);
}

#[test]
fn reset_forgets_the_streams() {
    let mut player = Player::new();
    player.set_stage(&[seat(A, 100)]);
    let mut feeds = [Feed::steady(A, 1.0, |_| flat(0.3))];
    let mut from = 0;
    play(&mut player, &mut feeds, &mut from, 0.6);
    player.reset();
    let left = play(&mut player, &mut [], &mut from, 0.3);
    assert!(left.iter().all(|s| *s == 0.0));
    let mut feeds = [Feed::steady(A, 1.0, |_| flat(0.3))];
    let left = play(&mut player, &mut feeds, &mut 0, 0.6);
    assert!((left.last().unwrap() - 0.3).abs() < 0.001);
}
