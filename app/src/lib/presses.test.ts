// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { DONE_MS, NO_ANSWER, PRESS_WAIT_MS, answered, hostLeft, pressStatus, refocus, refocusAt, settled, started } from "./presses.ts";

const SHARE = { member: 2, source: 0 };
const OTHER = { member: 3, source: 0 };

test("a press that went through shows its tick, then clears", () => {
  const p = started(SHARE, "next", 1000);
  assert.equal(pressStatus(p, SHARE), "Next: waiting for the player.");
  const a = answered(p, { key: SHARE, action: "next", message: null }, 1015);
  assert.equal(a.message, null);
  assert.equal(a.press?.state, "done");
  assert.equal(pressStatus(a.press, SHARE), "Next: done.");
  assert.equal(settled(a.press, 1015 + DONE_MS - 1).press?.state, "done");
  assert.deepEqual(settled(a.press, 1015 + DONE_MS), { press: null, message: null });
});

test("the combined key goes by the name the design gives it", () => {
  assert.equal(pressStatus(started(SHARE, "playPause", 0), SHARE), "Play or pause: waiting for the player.");
});

test("a refused press ends with the room's reason", () => {
  const p = started(SHARE, "playPause", 0);
  const why = "Only the host and the sharer can control this player.";
  assert.deepEqual(answered(p, { key: SHARE, action: "playPause", message: why }, 40), { press: null, message: why });
});

test("an answer nothing waits for changes nothing and says nothing", () => {
  const p = started(SHARE, "next", 0);
  for (const e of [
    { key: OTHER, action: "next", message: "Too fast. Try again in a moment." },
    { key: SHARE, action: "previous", message: null },
  ]) {
    assert.deepEqual(answered(p, e, 10), { press: p, message: null });
  }
  assert.deepEqual(answered(null, { key: SHARE, action: "next", message: "No player to control." }, 10), { press: null, message: null });
  const done = answered(p, { key: SHARE, action: "next", message: null }, 10).press;
  assert.deepEqual(answered(done, { key: SHARE, action: "next", message: null }, 20), { press: done, message: null });
});

test("a press the room never answers gives up on its own", () => {
  const p = started(SHARE, "previous", 500);
  assert.deepEqual(settled(p, 500 + PRESS_WAIT_MS - 1), { press: p, message: null });
  assert.deepEqual(settled(p, 500 + PRESS_WAIT_MS), { press: null, message: NO_ANSWER });
});

test("the bar speaks only of its own share's press", () => {
  assert.equal(pressStatus(started(SHARE, "next", 0), OTHER), "");
  assert.equal(pressStatus(null, SHARE), "");
});

test("a host change ends a press still waiting, and leaves a tick alone", () => {
  const p = started(SHARE, "next", 0);
  assert.deepEqual(hostLeft(p), { press: null, message: NO_ANSWER });
  const done = answered(p, { key: SHARE, action: "next", message: null }, 50).press;
  assert.deepEqual(hostLeft(done), { press: done, message: null });
  assert.deepEqual(hostLeft(null), { press: null, message: null });
});

test("a key that goes hands the focus to the key at its place, else the last, else none", () => {
  // Previous goes from Previous, Play/Pause and Next: Play/Pause is at its place now.
  assert.equal(refocusAt(0, 2), 0);
  // Play/Pause goes from between the two: Next is at its place now.
  assert.equal(refocusAt(1, 2), 1);
  // Next goes from the end of the row: the last key left.
  assert.equal(refocusAt(2, 2), 1);
  assert.equal(refocusAt(1, 0), null);
});

/** A page's focus: an element takes it when shown, and a hidden one refuses it, as in the DOM.
 * `scrolls` lists each element asked to scroll to the focus. */
function page() {
  let active: { name: string } | null = null;
  const scrolls: string[] = [];
  const el = (name: string, shown = true) => {
    const e = {
      name,
      focus: (options?: { preventScroll?: boolean }) => {
        if (!options?.preventScroll) scrolls.push(name);
        if (shown) active = e;
      },
    };
    return e;
  };
  return { el, active: () => active, scrolls };
}

test("the focus goes to a key, else the bar, else the heading when a compact bar hides", () => {
  for (const [keys, barShown, want] of [
    [["previous", "next"], true, "next"],
    [[], true, "bar"],
    [[], false, "heading"],
  ] as const) {
    const p = page();
    refocus(2, true, keys.map((k) => p.el(k)), p.el("bar", barShown), p.el("heading"), p.active);
    assert.equal(p.active()?.name, want, `${keys.length} keys left, the bar ${barShown ? "shown" : "hidden"}`);
  }
});

test("only a focus the keyboard showed scrolls to the heading", () => {
  for (const shown of [true, false]) {
    const p = page();
    refocus(0, shown, [], p.el("bar", false), p.el("heading"), p.active);
    assert.equal(p.active()?.name, "heading");
    assert.deepEqual(p.scrolls, shown ? ["bar", "heading"] : [], `a focus ${shown ? "the keyboard showed" : "a click left"}`);
  }
});
