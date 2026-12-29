import { test } from "node:test";
import assert from "node:assert/strict";
import { hostMenuItems, nextHostTitle, transferConfirmLines } from "./transfer.ts";
import { iso } from "./notice.ts";

const bo = { idx: 2, name: "Bo", away: false };

test("a member offers Make host now and Make next host", () => {
  assert.deepEqual(hostMenuItems(bo, null), [{ kind: "now", disabled: false }, { kind: "next", disabled: false }]);
});

test("the heir is not offered Make next host", () => {
  assert.deepEqual(hostMenuItems(bo, 2), [{ kind: "now", disabled: false }]);
});

test("an away member's items stay, disabled, and say why", () => {
  const why = `Reconnecting. Wait until ${iso("Bo")} is back.`;
  assert.deepEqual(hostMenuItems({ ...bo, away: true }, null), [
    { kind: "now", disabled: true, why },
    { kind: "next", disabled: true, why },
  ]);
});

test("an away heir offers only a disabled Make host now", () => {
  const items = hostMenuItems({ ...bo, away: true }, 2);
  assert.equal(items.length, 1);
  assert.equal(items[0].disabled, true);
});

test("the Next host chip's title fits the host, the next host and everyone else", () => {
  assert.equal(nextHostTitle(0, 0, 2, "Ada"), "Hosts the room when you leave");
  assert.equal(nextHostTitle(2, 0, 2, "Ada"), `You host the room when ${iso("Ada")} leaves`);
  assert.equal(nextHostTitle(1, 0, 2, "Ada"), `Hosts the room when ${iso("Ada")} leaves`);
});

test("the confirm names what moves and what stays", () => {
  const lines = transferConfirmLines("Bo", [], false);
  assert.equal(lines.length, 3);
  assert.match(lines[0], /gets the host's controls/);
  assert.match(lines[2], /You stay in the room with your shares and songs\.$/);
});

test("a waiting knock and Ask to Join each add a line before the last", () => {
  const lines = transferConfirmLines("Bo", ["Gus"], true);
  assert.equal(lines.length, 5);
  assert.equal(lines[2], `${iso("Gus")} is waiting to be let in. ${iso("Gus")} will need a new link from ${iso("Bo")}.`);
  assert.equal(lines[3], `Your Join button leaves your Discord profile. ${iso("Bo")}'s shows there instead if ${iso("Bo")} shares it.`);
});

test("several knocks share one line", () => {
  assert.match(transferConfirmLines("Bo", ["Gus", "Hal"], false)[2], /^2 people are waiting/);
});
