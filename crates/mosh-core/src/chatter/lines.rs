//! The canned lines: every quip by its cue, and every answer with what it suits, each with the
//! feeling it says it in. Every app shows these, so they travel as ids, and a line's index is its
//! id on the wire. Append only: never reorder, edit or remove a line. A build that adds one must
//! speak a new ALPN, so a peer whose tables lack it never meets it (see
//! `released_peers_never_get_a_line_they_lack`).

use super::Feeling::{Chill, Confused, Excited, Smug, Weird, Wholesome};
use super::{Cue, Feeling, Fit};

/// The canned quips, by [`Cue`] in declaration order.
pub const QUIPS: [&[(Feeling, &str)]; Cue::COUNT] = [
    // SongChange
    &[
        (Excited, "New song! Recalibrating my antennae."),
        (Excited, "Ooh, a fresh transmission."),
        (Excited, "Next track. Brace your tentacles."),
        (Weird, "This one came from another galaxy."),
        (Chill, "Switching frequencies…"),
        (Confused, "A new signal! Scanning…"),
    ],
    // StageEmpty
    &[
        (Confused, "Silence. Did the mothership leave?"),
        (Confused, "Hello? Is this thing on?"),
        (Excited, "Empty stage. Beam something up!"),
        (Chill, "So quiet out here in the void."),
    ],
    // Quiet
    &[
        (Chill, "Shh… I can hear the stars."),
        (Weird, "So soft. My antennae tingle."),
        (Chill, "Whisper mode engaged."),
        (Confused, "Is it… sleeping?"),
    ],
    // Loud
    &[
        (Excited, "WHOA. My ears just left orbit."),
        (Excited, "That one rattled my saucer!"),
        (Smug, "Volume level: supernova."),
        (Weird, "My antennae are vibrating!"),
    ],
    // Fast
    &[
        (Confused, "Too fast! My tentacles can't keep up."),
        (Excited, "Warp speed, engaged!"),
        (Smug, "This tempo breaks light speed."),
        (Excited, "Hyperdrive groove!"),
    ],
    // Slow
    &[
        (Chill, "Slow orbit. I like it."),
        (Chill, "Drifting through space…"),
        (Chill, "Time to float."),
        (Wholesome, "A lazy moon kind of song."),
    ],
];

/// The canned answers, each with what it may answer.
pub const REPLIES: &[(Fit, Feeling, &str)] = &[
    (Fit::Any, Excited, "Agreed!"),
    (Fit::Any, Weird, "My antennae concur."),
    (Fit::Any, Smug, "Seconded, earthling."),
    (Fit::Any, Weird, "Beep boop. Yes."),
    (Fit::Any, Wholesome, "👽👍"),
    (Fit::Any, Excited, "Ha! Same."),
    (Fit::Any, Weird, "Transmitting agreement…"),
    (Fit::Cue(Cue::SongChange), Wholesome, "Good pick, captain."),
    (Fit::Cue(Cue::SongChange), Excited, "🛸 I'm on board."),
    (Fit::Cue(Cue::StageEmpty), Chill, "I'll wait in orbit."),
    (Fit::Cue(Cue::Quiet), Chill, "Shh, you're right. 🌌"),
    (Fit::Cue(Cue::Loud), Excited, "My saucer too! ☄️"),
    (Fit::Cue(Cue::Fast), Excited, "Hold on to your horns!"),
    (Fit::Cue(Cue::Slow), Chill, "Floating with you. 🪐"),
];
