//! The host's `loves_current` record must stay bounded by the room while devices come and go.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::love::Fans;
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
    let mut s = RoomState::default();
    join(&mut s, peer(0), "host".into(), PeerAddr::default()).unwrap();
    let mut fans = Fans::default();
    fans.follow(&mut s, None);
    let before = LIVE.load(Relaxed);
    for n in 1..=50_000u32 {
        let idx = join(&mut s, peer(n), "visitor".into(), PeerAddr::default()).unwrap();
        assert!(!fans.set(&mut s, None, idx, None), "no flag changes");
        leave(&mut s, idx);
    }
    let grew = LIVE.load(Relaxed) - before;
    assert!(
        grew < 64 * 1024,
        "Fans grew by {grew} bytes for 50000 devices that left; the room holds {} member(s)",
        s.members.len()
    );
}
