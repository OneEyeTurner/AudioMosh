//! The host's `loves_current` record must stay bounded by the room while devices come and go.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::love::{Fans, Play};
use mosh_core::room::{RoomState, join, leave};

struct Counting;
static LIVE: AtomicIsize = AtomicIsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() as isize, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as isize, Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Counting = Counting;
/// The count is the whole process's, so the tests here measure one at a time. A test that
/// panics poisons the lock; the next takes it all the same and fails only on its own count.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn peer(n: u32) -> PeerId {
    let mut b = [0u8; 32];
    b[..4].copy_from_slice(&n.to_le_bytes());
    PeerId(b)
}

/// One play holds the stage (here an idle room: nothing on stage). Devices join through a link,
/// say their word once, as every `Room` does on each connection (`LovesCurrent(None)`), and
/// leave. No flag ever changes, yet the host keeps a record for every device that came by.
#[test]
fn flag_record_stays_bounded_while_devices_come_and_go_during_one_play() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = RoomState::default();
    join(&mut s, peer(0), "host".into(), PeerAddr::default()).unwrap();
    let mut fans = Fans::default();
    fans.follow(&mut s, &[]);
    let before = LIVE.load(Relaxed);
    for n in 1..=50_000u32 {
        let idx = join(&mut s, peer(n), "visitor".into(), PeerAddr::default()).unwrap();
        assert!(!fans.set(&mut s, &[], idx, None), "no flag changes");
        leave(&mut s, idx);
    }
    let grew = LIVE.load(Relaxed) - before;
    assert!(
        grew < 64 * 1024,
        "Fans grew by {grew} bytes for 50000 devices that left; the room holds {} member(s)",
        s.members.len()
    );
}

/// One play holds the stage. Devices join, each turns its flag on for the play, and leaves. Each
/// change counts for its device during the play, so the host keeps a count for every device that
/// changed its flag, up to the counts it drops for members who left.
#[test]
fn flag_record_stays_bounded_while_devices_turn_their_flags_on_and_leave() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = RoomState::default();
    join(&mut s, peer(0), "host".into(), PeerAddr::default()).unwrap();
    let play = Play::Queued { entry: 1 };
    let mut fans = Fans::default();
    fans.follow(&mut s, &[play]);
    let before = LIVE.load(Relaxed);
    for n in 1..=50_000u32 {
        let idx = join(&mut s, peer(n), "visitor".into(), PeerAddr::default()).unwrap();
        assert!(
            fans.set(&mut s, &[play], idx, Some(play)),
            "device {n} turns its flag on"
        );
        leave(&mut s, idx);
    }
    let grew = LIVE.load(Relaxed) - before;
    assert!(
        grew < 64 * 1024,
        "Fans grew by {grew} bytes for 50000 devices that turned their flags on and left"
    );
}
