// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { iso, queueNote } from "./notice.ts";

const live = (owner, mine = false) => ({ kind: "live", owner, mine });

test("a live share on stage in Queue mode plays until someone queues a song", () => {
  const note = queueNote({ mode: "queue", onStage: live("Ada"), queued: 0 });
  assert.equal(note, `Queue mode: playing ${iso("Ada")}'s audio until someone queues a song.`);
});

test("my own share on stage reads as your audio", () => {
  const note = queueNote({ mode: "queue", onStage: live("Bo", true), queued: 0 });
  assert.equal(note, "Queue mode: playing your audio until someone queues a song.");
});

test("a share that waits for a queued song says the song is next", () => {
  const note = queueNote({ mode: "queue", onStage: live("Ada"), queued: 1 });
  assert.equal(note, `Queue mode: playing ${iso("Ada")}'s audio until the next song starts.`);
});

test("an empty stage in Queue mode says what starts it", () => {
  assert.equal(
    queueNote({ mode: "queue", onStage: null, queued: 0 }),
    "Queue mode: queue a song or share some audio to start the stage.",
  );
  assert.equal(queueNote({ mode: "queue", onStage: null, queued: 2 }), "Queue mode: waiting for the next song to start.");
});

test("a queued track on stage and every other mode add no line", () => {
  assert.equal(queueNote({ mode: "queue", onStage: { kind: "queued", owner: "Ada", mine: false }, queued: 1 }), null);
  for (const mode of ["open", "elected", "roundRobin"]) {
    assert.equal(queueNote({ mode, onStage: live("Ada"), queued: 0 }), null, mode);
    assert.equal(queueNote({ mode, onStage: null, queued: 0 }), null, mode);
  }
});

test("a peer's name is isolated, so it cannot reorder the line", () => {
  const name = "שלום";
  const note = queueNote({ mode: "queue", onStage: live(name), queued: 0 });
  assert.ok(note.includes(iso(name)));
});
