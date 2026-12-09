// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { claimFor, claimLabel, myQueueOnStage, panelNote, panelTracks, playingTracks, queueRow, spotlightFreed } from "./spotlight.ts";

const Q = 255;
// Me (1) and a friend (2). The friend shares a tone; the queue holds a track of each of us.
const view = (over = {}) => ({
  me: 1,
  mode: { kind: "open" },
  stage: null,
  members: [
    { idx: 1, sources: [] },
    { idx: 2, sources: [{ id: 0, label: "Tone" }] },
  ],
  queue: [{ id: 7, owner: 2, title: "That's So True" }, { id: 8, owner: 1, title: "Night Drive" }, { id: 9, owner: 1, title: "Sunrise" }],
  ...over,
});

test("in Open mode the track on stage is the first of the stage owner's queue", () => {
  assert.deepEqual(playingTracks(view({ stage: { member: 1, source: Q } })), [8]);
  assert.deepEqual(playingTracks(view({ stage: { member: 2, source: 0 } })), [], "a live share");
  assert.deepEqual(playingTracks(view()), [], "nothing on stage");
  assert.deepEqual(playingTracks(view({ mode: { kind: "queue" } })), [7], "Queue mode plays the head");
  assert.deepEqual(playingTracks(view({ mode: { kind: "elected" }, stage: { member: 1, source: Q } })), []);
  assert.equal(myQueueOnStage(view({ stage: { member: 1, source: Q } })), true);
  assert.equal(myQueueOnStage(view({ stage: { member: 2, source: Q } })), false);
});

test("in Multi every seated queue plays its owner's first track", () => {
  const seats = [{ key: { member: 2, source: Q } }, { key: { member: 1, source: Q } }, { key: { member: 3, source: 0 } }];
  const multi = view({ mode: { kind: "multi" }, stage: seats[0].key, seats });
  assert.deepEqual(playingTracks(multi), [7, 8], "in seat order, one per queue, none for a live share");
  assert.equal(myQueueOnStage(multi), true);
  const live = view({ mode: { kind: "multi" }, seats: [{ key: { member: 1, source: 0 } }] });
  assert.equal(myQueueOnStage(live), false);
  assert.deepEqual(playingTracks(live), []);
  assert.equal(panelNote(view({ mode: { kind: "multi" } })), "Your tracks play when you join the stage.");
  assert.equal(queueRow(view({ mode: { kind: "multi" } }), 1)?.label, "Your queue, 2 tracks");
});

test("the spotlight toast starts once, when an Open stage goes empty", () => {
  const held = view({ stage: { member: 2, source: 0 } });
  const empty = view();
  assert.equal(spotlightFreed(held, empty), true);
  assert.equal(spotlightFreed(empty, view()), false, "still empty: not again");
  assert.equal(spotlightFreed(null, empty), false, "a first view is no change");
  assert.equal(spotlightFreed(held, view({ stage: { member: 2, source: 1 } })), false, "someone holds it");
  assert.equal(spotlightFreed(view({ mode: { kind: "queue" }, stage: { member: 2, source: Q } }), view({ mode: { kind: "queue" } })), false, "only in Open mode");
});

test("the member who emptied the stage gets no toast, unless their queue ran out", () => {
  assert.equal(spotlightFreed(view({ stage: { member: 1, source: 0 } }), view()), false, "I stopped my share");
  assert.equal(spotlightFreed(view({ stage: { member: 1, source: Q } }), view()), true, "my queue ran out");
  assert.equal(spotlightFreed(view({ stage: { member: 2, source: Q } }), view()), true, "a friend's queue ran out");
  const theirs = view({ stage: { member: 2, source: Q }, queue: [{ id: 7, owner: 2 }] });
  const empty = view({ queue: [] });
  assert.equal(spotlightFreed(theirs, empty, { entry: 7, kicked: null }), false, "I skipped or removed their last track");
  assert.equal(spotlightFreed(theirs, empty, { entry: 6, kicked: null }), true, "an older entry I ended is no cause");
  assert.equal(spotlightFreed(view({ stage: { member: 2, source: 0 } }), view(), { entry: null, kicked: 2 }), false, "I kicked the member on stage");
  const mineOnStage = view({ stage: { member: 1, source: Q }, queue: [{ id: 8, owner: 1 }] });
  assert.equal(spotlightFreed(mineOnStage, empty, { entry: 8, kicked: null }), true, "I skipped my own last track: my queue ran out");
});

test("Take the stage uses my live share, else my queue, else opens the Share sheet", () => {
  const sharing = view({ members: [{ idx: 1, sources: [{ id: Q, label: "song" }, { id: 3, label: "Cider" }] }] });
  const share = claimFor(sharing);
  assert.deepEqual(share, { kind: "share", source: 3, label: "Cider" });
  assert.equal(claimLabel(share), "Take the stage with Cider");
  const queue = claimFor(view());
  assert.deepEqual(queue, { kind: "queue" });
  assert.equal(claimLabel(queue), "Take the stage with your queue");
  const sheet = claimFor(view({ queue: [{ id: 7, owner: 2 }] }));
  assert.deepEqual(sheet, { kind: "sheet" });
  assert.equal(claimLabel(sheet), "Share audio to take the stage");
});

test("outside Queue mode the queue panel lists only my tracks", () => {
  const ids = (v) => panelTracks(v).map((q) => q.id);
  assert.deepEqual(ids(view()), [8, 9], "Open: a friend's track is theirs, not mine");
  assert.deepEqual(ids(view({ queue: [{ id: 7, owner: 2, title: "That's So True" }] })), [], "only a friend queued");
  assert.deepEqual(ids(view({ mode: { kind: "elected" } })), [8, 9]);
  assert.deepEqual(ids(view({ mode: { kind: "roundRobin", turnMs: 60000 } })), [8, 9]);
  assert.deepEqual(ids(view({ mode: { kind: "queue" } })), [7, 8, 9], "Queue mode shares one queue with the room");
});

test("in Open mode each member's card shows their waiting queue: its count and next track", () => {
  assert.deepEqual(queueRow(view(), 1), { label: "Your queue, 2 tracks", next: "Night Drive" });
  assert.deepEqual(queueRow(view(), 2), { label: "Queue, 1 track", next: "That's So True" });
  assert.equal(queueRow(view({ queue: [{ id: 7, owner: 2, title: "That's So True" }] }), 1), null, "my queue is empty");
  const theirsLive = view({ members: [{ idx: 1, sources: [] }, { idx: 2, sources: [{ id: 0, label: "Tone" }, { id: Q, label: "That's So True" }] }] });
  assert.equal(queueRow(theirsLive, 2), null, "a published queue is a source row already");
  for (const kind of ["elected", "roundRobin", "queue"]) {
    assert.equal(queueRow(view({ mode: { kind } }), 2), null, `${kind}: no personal queue takes the stage`);
    assert.equal(queueRow(view({ mode: { kind } }), 1), null, `${kind}: nor mine`);
  }
});

test("the queue panel's line says when my tracks play", () => {
  assert.equal(panelNote(view()), "Your tracks play when you take the stage.");
  assert.equal(panelNote(view({ queue: [{ id: 7, owner: 2, title: "That's So True" }] })), "Queue songs, then take the stage to play them.", "a friend's tracks show on their card");
  assert.equal(panelNote(view({ queue: [] })), "Queue songs, then take the stage to play them.");
  for (const kind of ["elected", "roundRobin"]) {
    assert.equal(panelNote(view({ mode: { kind } })), "This mode plays no queue. Your tracks wait for Queue, Open or Multi mode.");
    assert.equal(panelNote(view({ mode: { kind }, queue: [{ id: 7, owner: 2, title: "That's So True" }] })), "Queue mode plays friends' songs in turn. Add files now and they wait for it.");
  }
  assert.equal(panelNote(view({ mode: { kind: "queue" } })), null, "Queue mode keeps its copy");
});
