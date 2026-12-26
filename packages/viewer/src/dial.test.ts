import { describe, expect, test } from "vitest";
import { clampParam, DialPacer, DragAngle, SET_MS, shownParam, stepped, stepsOf } from "./dial";
import type { LiveParam, Reply } from "./protocol";

const deg = (d: number) => (d * Math.PI) / 180;
const DETENTS: LiveParam = { ref: "@knob.detents", unit: "1", step: 1, start: 0 };
const POSITION: LiveParam = { ref: "@pot1.position", unit: "1", min: 0, max: 1, start: 0.5 };
const ok: Reply = { ok: true, session: "s", state: "paused", t_ms: 0 };
const refused: Reply = { ok: false, error: { code: "value", message: "no", hint: "" }, session: "s", state: "paused", t_ms: 0 };

describe("DragAngle", () => {
  test("adds each move's short way round, across the ±180° seam and past whole turns", () => {
    const drag = new DragAngle(deg(170));
    expect(drag.to(deg(-170))).toBeCloseTo(deg(20));
    expect(drag.to(deg(0))).toBeCloseTo(deg(190));
    let total = 0;
    for (let k = 1; k <= 36; k += 1) total = drag.to(deg(10 * k));
    expect(total).toBeCloseTo(deg(550));
  });

  test("turns back the other way", () => {
    const drag = new DragAngle(0);
    drag.to(deg(-90));
    expect(drag.to(deg(-180))).toBeCloseTo(deg(-180));
    expect(drag.to(deg(90))).toBeCloseTo(deg(-270));
  });
});

describe("stepsOf", () => {
  test("rounds to the nearest whole step, so a step goes past half of it", () => {
    const per = deg(18);
    expect([deg(8.9), deg(9.1), deg(90), deg(-90), deg(-8.9), deg(-180)].map((a) => stepsOf(a, per))).toEqual([0, 1, 5, -5, 0, -10]);
    expect(Object.is(stepsOf(deg(-1), per), -0)).toBe(false);
  });
});

describe("clampParam", () => {
  test("holds a count inside inclusive and exclusive bounds, and leaves an unbounded one", () => {
    expect(clampParam(DETENTS, -12345)).toBe(-12345);
    expect(clampParam({ ...DETENTS, min: -2, max: 2 }, 5)).toBe(2);
    expect(clampParam({ ...DETENTS, above: 0, below: 10 }, -3)).toBe(1);
    expect(clampParam({ ...DETENTS, above: 0, below: 10 }, 30)).toBe(9);
  });
});

describe("DialPacer", () => {
  test("sends the newest count once the set in flight is answered, never one already sent", () => {
    const pacer = new DialPacer(DETENTS);
    pacer.start(3);
    expect(pacer.next(0)).toBeNull();
    pacer.want(4);
    expect(pacer.next(0)).toEqual({ cmd: "set", ref: "@knob.detents", value: 4 });
    expect(pacer.pending).toBe(4);
    pacer.want(5);
    pacer.want(7);
    expect(pacer.next(100)).toBeNull();
    pacer.replied(ok);
    expect(pacer.next(100)).toEqual({ cmd: "set", ref: "@knob.detents", value: 7 });
    pacer.replied(ok);
    expect(pacer.pending).toBeNull();
    pacer.want(7);
    expect(pacer.next(200)).toBeNull();
    pacer.want(3);
    expect(pacer.next(200)).toEqual({ cmd: "set", ref: "@knob.detents", value: 3 });
  });

  test("a set waits its time after the one before, however soon the session answers", () => {
    const pacer = new DialPacer(DETENTS);
    pacer.start(0);
    pacer.want(1);
    pacer.next(1000);
    pacer.replied(ok);
    pacer.want(2);
    expect(pacer.next(1010)).toBeNull();
    expect(pacer.waits(1010)).toBe(SET_MS - 10);
    expect(pacer.next(1000 + SET_MS)).toEqual({ cmd: "set", ref: "@knob.detents", value: 2 });
  });

  test("a refused or lost set leaves the count where it was, and the next change tries again", () => {
    const pacer = new DialPacer(DETENTS);
    pacer.start(0);
    pacer.want(1);
    pacer.next(0);
    pacer.replied(refused);
    expect(pacer.next(100)).toBeNull();
    pacer.want(2);
    expect(pacer.next(100)).toEqual({ cmd: "set", ref: "@knob.detents", value: 2 });
    pacer.replied(null);
    expect(pacer.next(200)).toBeNull();
  });

  test("a value something else set is the one the hand starts from, so the same value goes again", () => {
    const pacer = new DialPacer(POSITION);
    const [older, newer, set] = [{}, {}, {}];
    pacer.start(0.5);
    expect(pacer.shows(0.5, older)).toBe(false);
    pacer.want(0.6);
    pacer.next(0);
    pacer.replied(ok, older);
    // The page still has the frame from before the set, which says nothing new.
    expect(pacer.shows(0.5, older)).toBe(false);
    expect(pacer.shows(0.6, newer)).toBe(false);
    pacer.want(0.6);
    expect(pacer.next(100)).toBeNull();
    expect(pacer.shows(0.9, set)).toBe(true);
    expect([pacer.value, pacer.next(100)]).toEqual([0.9, null]);
    pacer.want(0.6);
    expect(pacer.next(100)).toEqual({ cmd: "set", ref: "@pot1.position", value: 0.6 });
  });

  test("a stick away from its middle says where it springs back to, and one back there does not", () => {
    const pacer = new DialPacer(POSITION, 0.5);
    pacer.start(0.5);
    pacer.want(0.9);
    expect(pacer.next(0)).toEqual({ cmd: "set", ref: "@pot1.position", value: 0.9, rest: 0.5 });
    pacer.replied(ok);
    pacer.want(0.5);
    expect(pacer.next(100)).toEqual({ cmd: "set", ref: "@pot1.position", value: 0.5 });
  });

  test("a drag settles once the session has its last value", async () => {
    const pacer = new DialPacer(POSITION);
    pacer.start(0.5);
    pacer.want(0.9);
    pacer.next(0);
    pacer.want(0.8);
    let settled = false;
    const settles = pacer.settled().then(() => (settled = true));
    pacer.replied(ok);
    await Promise.resolve();
    expect([pacer.from, settled]).toEqual([0.5, false]);
    pacer.next(100);
    pacer.replied(ok);
    await settles;
  });

  test("the middle a stick springs back to goes even when the set before it is lost", () => {
    const pacer = new DialPacer(POSITION);
    pacer.start(0.5);
    pacer.want(0.9);
    pacer.next(0);
    pacer.want(0.5);
    pacer.replied(null);
    expect(pacer.next(100)).toBeNull();
    pacer.start(0.5);
    pacer.want(0.9);
    pacer.next(200);
    pacer.replied(ok);
    pacer.want(0.8);
    pacer.next(300);
    pacer.want(0.5);
    pacer.replied(null);
    expect(pacer.next(400)).toEqual({ cmd: "set", ref: "@pot1.position", value: 0.5 });
  });
});

describe("a potentiometer", () => {
  test("stops at its ends and turns back as soon as the drag does", () => {
    const drag = new DragAngle(0, deg(-150), deg(30));
    expect(drag.by(deg(80))).toBeCloseTo(deg(30));
    expect(drag.by(deg(-10))).toBeCloseTo(deg(20));
  });

  test("goes in hundredths of its range, as its slider does, and its label keeps its width", () => {
    expect([0.333, 1.2, -3].map((value) => stepped(POSITION, value))).toEqual([0.33, 1, 0]);
    expect([0.5, 1].map((value) => shownParam(POSITION, value))).toEqual(["0.50", "1.00"]);
  });
});
