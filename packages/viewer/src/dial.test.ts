import { describe, expect, test } from "vitest";
import { clampParam, DialPacer, DragAngle, stepsOf } from "./dial";
import type { LiveParam, Reply } from "./protocol";

const deg = (d: number) => (d * Math.PI) / 180;
const DETENTS: LiveParam = { ref: "@knob.detents", unit: "1", step: 1, start: 0 };
const ok: Reply = { ok: true, session: "s", state: "paused", t_ps: 0 };
const refused: Reply = { ok: false, error: { code: "value", message: "no", hint: "" }, session: "s", state: "paused", t_ps: 0 };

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
    expect(pacer.next()).toBeNull();
    pacer.want(4);
    expect(pacer.next()).toEqual({ cmd: "set", ref: "@knob.detents", value: 4 });
    expect(pacer.pending).toBe(4);
    pacer.want(5);
    pacer.want(7);
    expect(pacer.next()).toBeNull();
    pacer.replied(ok);
    expect(pacer.pending).toBeNull();
    expect(pacer.next()).toEqual({ cmd: "set", ref: "@knob.detents", value: 7 });
    pacer.replied(ok);
    pacer.want(7);
    expect(pacer.next()).toBeNull();
    pacer.want(3);
    expect(pacer.next()).toEqual({ cmd: "set", ref: "@knob.detents", value: 3 });
  });

  test("a refused or lost set leaves the count where it was, and the next change tries again", () => {
    const pacer = new DialPacer(DETENTS);
    pacer.start(0);
    pacer.want(1);
    pacer.next();
    pacer.replied(refused);
    expect(pacer.next()).toBeNull();
    pacer.want(2);
    expect(pacer.next()).toEqual({ cmd: "set", ref: "@knob.detents", value: 2 });
    pacer.replied(null);
    expect(pacer.next()).toBeNull();
  });
});
