import { test } from "node:test";
import assert from "node:assert/strict";
import { LIT, latencyCounter, latencyName, parseLatency } from "./latency.ts";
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

test("the accessible name says the figure, what it measures, the level and its parts", () => {
  assert.equal(latencyName(heard, false), "312 ms to hear the host, good: 24 ms on the network and 288 ms in their buffer and speakers");
  assert.equal(latencyName(heard, true), "312 ms to hear the host, good: 24 ms on the network and 288 ms in your buffer and speakers");
  assert.equal(latencyName(net, false), "140 ms network delay to the host, fair. They report no buffer delay, so they hear the host later than this");
  assert.equal(latencyName(net, true), "140 ms network delay to the host, fair. You report no buffer delay, so you hear the host later than this");
});
