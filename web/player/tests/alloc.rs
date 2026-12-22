//! `render` runs on the audio thread, so it must not allocate. Its own binary: the allocator is global.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use mosh_player::{FRAME_LEN, Player, Seat};

struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::SeqCst);
        unsafe { System.alloc(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::SeqCst);
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[test]
fn render_allocates_nothing() {
    let mut player = Player::new();
    let seats = [1, 2, 3, 4].map(|key| Seat { key, level: 80 });
    player.set_stage(&seats);
    let pcm = [0.1; FRAME_LEN];
    let mut in_render = 0;
    let mut render = |player: &mut Player, blocks: usize| {
        let before = ALLOCATIONS.load(Ordering::SeqCst);
        for _ in 0..blocks {
            player.render();
        }
        in_render += ALLOCATIONS.load(Ordering::SeqCst) - before;
    };
    let push = |player: &mut Player, seqs: std::ops::Range<u32>| {
        for seq in seqs {
            for s in &seats {
                if seq % 17 != 5 {
                    player.push(s.key, seq, &pcm);
                }
            }
        }
    };
    push(&mut player, 0..12);
    render(&mut player, 40);
    for seq in 12..100 {
        push(&mut player, seq..seq + 1);
        render(&mut player, 8);
    }
    push(&mut player, 100..140);
    render(&mut player, 200);
    push(&mut player, 140..160);
    render(&mut player, 20);
    player.set_volume(0.3);
    player.set_stage(&seats[..1]);
    render(&mut player, 200);
    let stats = player.stats();
    assert!(stats[1] > 0.0 && stats[3] > 0.0, "{stats:?}");
    assert_eq!(in_render, 0);
}
