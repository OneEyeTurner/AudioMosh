//! Plays a song through the stage bars' `Analyzer` and an alien's `Ear` once for each join time
//! from `<from>` to `<to>` seconds into it, every 5 ms. Prints which sound cue the alien says
//! first after each join, which is the one line its default temperament gives it in 5 min, and how
//! many joins hear a passage cue at all. The alien hears the song 4 times a second from its join
//! and says a cue at its next look, every 5 s, as `mosh_engine::chatter::run` does.
//!
//! `cargo run -p mosh-audio --example ear_sweep -- <file> <from> <to> [<offset>]`
//!
//! `<offset>` is the song time, in seconds, at which the file starts, for a recording that starts
//! late. All times printed are song times.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use mosh_audio::file::FileSource;
use mosh_audio::levels::{Analyzer, BANDS};
use mosh_core::chatter::Cue;
use mosh_core::chatter::ear::{Ear, Heard};

const BLOCK_MS: u64 = 10;
const HEAR_MS: u64 = 250;
const LOOK_MS: u64 = 5_000;
const JOIN_STEP_MS: u64 = 5;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let secs = |i: usize| -> u64 {
        args.get(i).map_or(0, |a| {
            (a.parse::<f64>().expect("a time in seconds") * 1000.0).round() as u64
        })
    };
    assert!(
        args.len() >= 3,
        "usage: ear_sweep <file> <from> <to> [<offset>]"
    );
    let (from, to, offset) = (secs(1), secs(2), secs(3));
    let heard = measure(Path::new(&args[0]));
    let end = offset + heard.len() as u64 * BLOCK_MS;
    let mut first: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut ever: HashMap<Cue, usize> = HashMap::new();
    let joins: Vec<u64> = (from.max(offset)..to)
        .step_by(JOIN_STEP_MS as usize)
        .collect();
    for &join in &joins {
        let cues = cues(&heard, join - offset, end - offset);
        let (name, at) = match cues.first() {
            Some(&(cue, at)) => (format!("{cue:?}"), at + offset),
            None => ("nothing".into(), 0),
        };
        first.entry(name).or_default().push(at);
        for (cue, _) in cues {
            *ever.entry(cue).or_default() += 1;
        }
    }
    println!(
        "{} joins from {:.2} to {:.2} s, every {JOIN_STEP_MS} ms",
        joins.len(),
        from as f64 / 1000.0,
        to as f64 / 1000.0
    );
    println!("first cue  joins  share  said at");
    for (name, ats) in &first {
        let said = match (ats.iter().min(), ats.iter().max()) {
            (Some(&a), Some(&b)) if name != "nothing" => {
                format!("{:.1} to {:.1} s", a as f64 / 1000.0, b as f64 / 1000.0)
            }
            _ => "-".into(),
        };
        let share = 100.0 * ats.len() as f64 / joins.len() as f64;
        println!("{name:<10} {:>5}  {share:>4.0}%  {said}", ats.len());
    }
    let heard_by = |cue| ever.get(&cue).copied().unwrap_or(0);
    println!(
        "joins that hear Loud at all: {}, Quiet: {}",
        heard_by(Cue::Loud),
        heard_by(Cue::Quiet)
    );
}

/// What the alien hears at the end of each 10 ms block of `path`: the mean of the bands and the
/// beat count.
fn measure(path: &Path) -> Vec<Heard> {
    let mut source = FileSource::open(path).expect("a song the queue can play");
    let mut samples = Vec::new();
    while source.read(&mut samples) > 0 {}
    let mut analyzer = Analyzer::new(48_000);
    samples
        .as_chunks::<{ 2 * 480 }>()
        .0
        .iter()
        .map(|block| {
            analyzer.push(block);
            let reading = analyzer.reading();
            Heard {
                level: reading.bands.iter().sum::<f32>() / BANDS as f32,
                beats: reading.beats,
            }
        })
        .collect()
}

/// The cues an alien that joins `join` ms into `heard` says, if it may speak at every look, each
/// with the file time it says it at.
fn cues(heard: &[Heard], join: u64, end: u64) -> Vec<(Cue, u64)> {
    let mut ear = Ear::default();
    let mut waiting = None;
    let mut said = Vec::new();
    let mut since = HEAR_MS;
    while join + since < end {
        let at = join + since;
        let reading = heard[(at / BLOCK_MS - 1) as usize];
        waiting = waiting.or(ear.hear(reading, since));
        if since.is_multiple_of(LOOK_MS)
            && let Some(cue) = waiting.take()
        {
            said.push((cue, at));
        }
        since += HEAR_MS;
    }
    said
}
