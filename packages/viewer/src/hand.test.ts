import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Hand } from "./hand";
import { Grace, GRACE_MS } from "./touch";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

/** A press that `hand` starts, and what it did. */
function press(hand: Hand, finger: boolean) {
  const did: string[] = [];
  const grace = new Grace(finger);
  hand.take({ kind: "press", grace, stop: () => did.push("stop"), letGo: (tapped) => did.push(tapped ? "let go of a tap" : "let go") });
  grace.run(() => did.push("press"));
  return did;
}

test("a finger taken away within its grace never acts, however long after", () => {
  const hand = new Hand();
  const did = press(hand, true);
  hand.end(false);
  vi.advanceTimersByTime(10 * GRACE_MS);
  expect(did).toEqual(["stop", "let go"]);
  expect(hand.gesture).toBeNull();
});

test("a finger that lifts within its grace acts first, and lets go of a tap", () => {
  const hand = new Hand();
  const did = press(hand, true);
  hand.end(true);
  expect(did).toEqual(["press", "stop", "let go of a tap"]);
});

test("a gesture ends once, whatever ends it after", () => {
  const hand = new Hand();
  const did = press(hand, false);
  hand.end(false);
  hand.end(true);
  expect(did).toEqual(["press", "stop", "let go"]);
});
