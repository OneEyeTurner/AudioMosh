//! Its own test binary, because a `#[global_allocator]` counts every allocation in the process.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use mosh_player::{FRAME_LEN, Player, Seat};

struct Counting;

// Per thread, so the test harness's other threads are not counted.
thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocations(f: impl FnOnce()) -> usize {
    let before = ALLOCATIONS.with(Cell::get);
    f();
    ALLOCATIONS.with(Cell::get) - before
}

/// Frames `seqs` of every seat, frame 5 of each 17 lost. Returns how many it pushed.
fn push(player: &mut Player, seats: &[Seat], seqs: std::ops::Range<u32>) -> usize {
    let pcm = [0.1; FRAME_LEN];
    let mut pushed = 0;
    for seq in seqs.filter(|seq| seq % 17 != 5) {
        for seat in seats {
            player.push(seat.key, seq, &pcm);
            pushed += 1;
        }
    }
    pushed
}

fn render(player: &mut Player, blocks: usize) {
    for _ in 0..blocks {
        player.render();
    }
}

/// The audio thread calls all of this. A packet's bytes are the one thing it allocates.
#[test]
fn a_player_allocates_only_each_packet_s_bytes() {
    let mut player = Player::new();
    let seats = [1, 2, 3, 4].map(|key| Seat { key, level: 80 });
    let others = [5, 6, 7, 8].map(|key| Seat { key, level: 80 });

    let mut pushed = 0;
    let used = allocations(|| {
        player.set_stage(&seats);
        pushed += push(&mut player, &seats, 0..12);
        render(&mut player, 40);
        for seq in 12..100 {
            pushed += push(&mut player, &seats, seq..seq + 1);
            render(&mut player, 8);
        }
        // Every slot taken: four new streams while the first four still fade out.
        player.set_stage(&others);
        pushed += push(&mut player, &others, 0..12);
        render(&mut player, 1);
        // Back again, before the faded ones are freed, then on, so a slot is taken twice.
        player.set_stage(&seats);
        pushed += push(&mut player, &seats, 100..112);
        player.set_stage(&others);
        pushed += push(&mut player, &others, 12..24);
        render(&mut player, 200);
        player.reset();
        pushed += push(&mut player, &others, 200..240);
        player.set_volume(0.3);
        render(&mut player, 200);
        player.set_stage(&others[..1]);
        render(&mut player, 200);
        let stats = player.stats();
        assert!(stats[1] > 0.0 && stats[3] > 0.0, "{stats:?}");
    });
    assert_eq!(used, pushed);
}
