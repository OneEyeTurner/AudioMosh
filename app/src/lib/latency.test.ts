import { test } from "node:test";
import assert from "node:assert/strict";
import { LIT, latencyCounter, latencyName, latencyTitle, parseLatency } from "./latency.ts";
import { iso } from "./notice.ts";
import type { LatencyView } from "./api";

const heard: LatencyView = { member: 1, heardMs: 312, level: "good", networkMs: 24, ownMs: 288 };
const net: LatencyView = { member: 2, heardMs: 140, level: "fair", networkMs: 140, ownMs: null };

test("fewer bars light as the level falls, so color is never the only signal", () => {
  assert.deepEqual([LIT.good, LIT.fair, LIT.poor], [3, 2, 1]);
});

test("a row parses only with a member, whole ms and a known level, once per member", () => {
  assert.deepEqual(parseLatency([heard, net, { ...heard, heardMs: 400 }]), [{ ...heard, heardMs: 400 }, net]);
  const bad = [null, { ...heard, member: 256 }, { ...heard, heardMs: 1.5 }, { ...heard, level: "great" }, { ...heard, ownMs: -1 }, { ...heard, networkMs: "24" }];
  assert.deepEqual(parseLatency(bad), []);
  assert.deepEqual(parseLatency("nope"), []);
});

test("the counter marks a network-only figure", () => {
  assert.equal(latencyCounter(heard), "312 ms");
  assert.equal(latencyCounter(net), "net 140 ms");
});

test("the accessible name says the figure, what it measures and the level", () => {
  assert.equal(latencyName(heard), "312 ms to hear the host, good");
  assert.equal(latencyName(net), "140 ms network delay to the host, fair");
});

test("the title breaks the figure down for the reader", () => {
  assert.equal(latencyTitle(heard, "Bo", false), `${iso("Bo")} hears the host 312 ms after it sends: 24 ms on the network, 288 ms in their buffer and speakers.`);
  assert.equal(latencyTitle(heard, "Bo", true), "You hear the host 312 ms after it sends: 24 ms on the network, 288 ms in your buffer and speakers.");
  assert.equal(latencyTitle(net, "Bo", false), "Network delay to the host: 140 ms one way. Their build does not report its buffer, so they hear the host later than this.");
});
