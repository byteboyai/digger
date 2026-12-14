// A source / preview switch asked for during an IME composition waits for it to end.
import { test } from "node:test";
import assert from "node:assert/strict";
import { DeferredSwitch } from "../.test-dist/src/view-switch.js";

function harness() {
  const state = { composing: false, applied: [] };
  const toggle = new DeferredSwitch((value) => state.applied.push(value), () => state.composing);
  return { state, toggle };
}

test("outside a composition the switch is applied at once", () => {
  const { state, toggle } = harness();
  toggle.request(true);
  assert.deepEqual(state.applied, [true]);
  toggle.compositionEnded();
  assert.deepEqual(state.applied, [true]);
});

test("during a composition the switch waits, and only the latest wish counts", () => {
  const { state, toggle } = harness();
  state.composing = true;
  toggle.request(true);
  toggle.request(false);
  toggle.request(true);
  assert.deepEqual(state.applied, []);
  state.composing = false;
  toggle.compositionEnded();
  assert.deepEqual(state.applied, [true]);
  toggle.compositionEnded();
  assert.deepEqual(state.applied, [true], "a wish is applied once");
});

test("a later immediate switch drops a wish left over from an interrupted composition", () => {
  const { state, toggle } = harness();
  state.composing = true;
  toggle.request(true);
  state.composing = false; // the composition vanished without a compositionend
  toggle.request(false);
  toggle.compositionEnded(); // the next composition ends
  assert.deepEqual(state.applied, [false]);
});
