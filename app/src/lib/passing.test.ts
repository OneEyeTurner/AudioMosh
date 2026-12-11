// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test, mock, afterEach } from "node:test";
import assert from "node:assert/strict";
import { ADDED_MS, PassingLine } from "./passing.ts";

afterEach(() => mock.timers.reset());

test("the added line goes after 6 s, a newer add starts the time again, and leaving the room cancels it", () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  let shown = "";
  let writes = 0;
  const line = new PassingLine((text) => { shown = text; writes++; }, ADDED_MS);

  line.show("Boing Beat");
  mock.timers.tick(5999);
  assert.equal(shown, "Boing Beat");
  mock.timers.tick(1);
  assert.equal(shown, "");

  line.show("Boing Beat");
  mock.timers.tick(4000);
  line.show("Second Song");
  mock.timers.tick(5999);
  assert.equal(shown, "Second Song", "the first add's time must not clear the second");
  mock.timers.tick(1);
  assert.equal(shown, "");

  line.show("Third Song");
  line.clear();
  assert.equal(shown, "");
  const before = writes;
  mock.timers.tick(60000);
  assert.equal(writes, before, "a cleared line's time must not fire");
});
