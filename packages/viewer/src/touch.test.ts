import { afterEach, describe, expect, test, vi } from "vitest";
import type { Reply } from "./protocol";
import { GRACE_MS, Grace, glassPixel, TouchPacer } from "./touch";

/** A round panel's glass as an st77916 draws it: opaque where a pixel's centre is inside the
 * circle of diameter `size`, transparent black elsewhere. */
function roundGlass(size: number): Uint8Array {
  const rgba = new Uint8Array(size * size * 4);
  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      const dx = 2 * x + 1 - size;
      const dy = 2 * y + 1 - size;
      if (dx * dx + dy * dy <= size * size) rgba[(y * size + x) * 4 + 3] = 255;
    }
  }
  return rgba;
}

const glass = roundGlass(360);

describe("glassPixel", () => {
  test("maps u across the columns and v down the rows of a 360 x 360 panel", () => {
    expect(glassPixel(0.5, 0.5, 360, 360, glass)).toEqual({ x: 180, y: 180 });
    expect(glassPixel(180.5 / 360, 90.5 / 360, 360, 360, glass)).toEqual({ x: 180, y: 90 });
    expect(glassPixel(0.25, 0.75, 360, 360, glass)).toEqual({ x: 90, y: 270 });
    // The circle's edge on each axis: row 0 and column 0 are on the glass at the middle.
    expect(glassPixel(179.5 / 360, 0, 360, 360, glass)).toEqual({ x: 179, y: 0 });
    expect(glassPixel(0, 0.5, 360, 360, glass)).toEqual({ x: 0, y: 180 });
    expect(glassPixel(359.9 / 360, 359.9 / 360 / 2, 360, 360, glass)).toEqual({ x: 359, y: 179 });
  });

  test("a point outside the round panel's circle is no touch", () => {
    // Pixel (0, 0), the corner, and (52, 52), just outside the circle on the diagonal.
    expect(glassPixel(0.5 / 360, 0.5 / 360, 360, 360, glass)).toBeNull();
    expect(glassPixel(52.5 / 360, 52.5 / 360, 360, 360, glass)).toBeNull();
    // (53, 53) is the first pixel on the diagonal whose centre is inside.
    expect(glassPixel(53.5 / 360, 53.5 / 360, 360, 360, glass)).toEqual({ x: 53, y: 53 });
    // Row 0 holds columns 167 to 192.
    expect(glassPixel(166.5 / 360, 0.5 / 360, 360, 360, glass)).toBeNull();
    expect(glassPixel(167.5 / 360, 0.5 / 360, 360, 360, glass)).toEqual({ x: 167, y: 0 });
    expect(glassPixel(192.5 / 360, 0.5 / 360, 360, 360, glass)).toEqual({ x: 192, y: 0 });
    expect(glassPixel(193.5 / 360, 0.5 / 360, 360, 360, glass)).toBeNull();
  });

  test("a point off the image is no touch", () => {
    for (const [u, v] of [
      [-0.01, 0.5],
      [1, 0.5],
      [0.5, -0.01],
      [0.5, 1],
      [Number.NaN, 0.5],
    ] as const) {
      expect(glassPixel(u, v, 360, 360, glass)).toBeNull();
    }
  });

  test("a rectangular opaque glass takes every pixel", () => {
    const rgba = new Uint8Array(128 * 64 * 4).fill(255);
    expect(glassPixel(0, 0, 128, 64, rgba)).toEqual({ x: 0, y: 0 });
    expect(glassPixel(0.999, 0.999, 128, 64, rgba)).toEqual({ x: 127, y: 63 });
  });
});

const ok = (landed_ps: number): Reply => ({ ok: true, session: "t", state: "playing", t_ms: 0, data: { landed_ms: landed_ps / 1e9 } });
const refused: Reply = { ok: false, session: "t", state: "paused", t_ms: 0, error: { code: "value", message: "no", hint: "" } };

describe("TouchPacer", () => {
  test("a tap is a press at its pixel and then a release, one in flight at a time", () => {
    const pacer = new TouchPacer("@tp");
    pacer.want({ x: 180, y: 90 });
    expect(pacer.next(0)).toEqual({ cmd: "press", ref: "@tp", x: 180, y: 90 });
    pacer.want(null);
    expect(pacer.next(0)).toBeNull();
    pacer.replied(ok(0));
    expect(pacer.next(0)).toEqual({ cmd: "release", ref: "@tp" });
    pacer.replied(ok(10_000_000_000));
    expect(pacer.next(0)).toBeNull();
    expect(pacer.active).toBe(false);
  });

  test("a drag sends only the newest place, once the report before it has landed", () => {
    const pacer = new TouchPacer("@tp");
    pacer.want({ x: 100, y: 180 });
    expect(pacer.next(5)).toEqual({ cmd: "press", ref: "@tp", x: 100, y: 180 });
    pacer.replied(ok(1_000));
    for (let x = 101; x <= 120; x += 1) pacer.want({ x, y: 180 });
    // The press lands at 1000 ps, and the session is still before it.
    expect(pacer.next(999)).toBeNull();
    expect(pacer.next(1_000)).toEqual({ cmd: "press", ref: "@tp", x: 120, y: 180 });
    pacer.replied(ok(10_000_001_000));
    pacer.want({ x: 121, y: 180 });
    expect(pacer.next(5_000_000_000)).toBeNull();
    // A lift goes at once: the session lands it a report period after the move.
    pacer.want(null);
    expect(pacer.next(5_000_000_000)).toEqual({ cmd: "release", ref: "@tp" });
  });

  test("a place the finger is already at sends nothing", () => {
    const pacer = new TouchPacer("@tp");
    pacer.want({ x: 10, y: 10 });
    pacer.next(0);
    pacer.replied(ok(0));
    pacer.want({ x: 10, y: 10 });
    expect(pacer.next(100)).toBeNull();
    expect(pacer.active).toBe(true);
  });

  test("a refused command is not sent again until the finger moves", () => {
    const pacer = new TouchPacer("@tp");
    pacer.want({ x: 10, y: 10 });
    pacer.next(0);
    pacer.replied(refused);
    expect(pacer.next(0)).toBeNull();
    expect(pacer.active).toBe(false);
    pacer.want({ x: 11, y: 10 });
    expect(pacer.next(0)).toEqual({ cmd: "press", ref: "@tp", x: 11, y: 10 });
    pacer.replied(null);
    expect(pacer.next(0)).toBeNull();
  });
});

describe("Grace", () => {
  afterEach(() => vi.useRealTimers());

  test("a finger's act waits for the grace, and only its latest act runs", () => {
    vi.useFakeTimers();
    const ran: string[] = [];
    const grace = new Grace(true);
    grace.run(() => ran.push("down at 10"));
    grace.run(() => ran.push("moved to 12"));
    vi.advanceTimersByTime(GRACE_MS - 1);
    expect(ran).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(ran).toEqual(["moved to 12"]);
    grace.run(() => ran.push("moved to 14"));
    expect(ran).toEqual(["moved to 12", "moved to 14"]);
  });

  test("a second finger within the grace drops the first finger's act, so nothing reaches the session", () => {
    vi.useFakeTimers();
    const ran: string[] = [];
    const grace = new Grace(true);
    grace.run(() => ran.push("press @tp 42 182"));
    expect(grace.waiting).toBe(true);
    grace.drop();
    vi.advanceTimersByTime(GRACE_MS * 2);
    grace.run(() => ran.push("moved"));
    grace.open();
    expect({ ran, waiting: grace.waiting }).toEqual({ ran: [], waiting: false });
  });

  test("a lift within the grace runs the act at once, so a quick tap still goes", () => {
    vi.useFakeTimers();
    const ran: string[] = [];
    const grace = new Grace(true);
    grace.run(() => ran.push("press"));
    grace.open();
    expect(ran).toEqual(["press"]);
    vi.advanceTimersByTime(GRACE_MS);
    expect(ran).toEqual(["press"]);
  });

  test("a mouse never waits", () => {
    const ran: string[] = [];
    const grace = new Grace(false);
    grace.run(() => ran.push("press"));
    expect({ ran, waiting: grace.waiting }).toEqual({ ran: ["press"], waiting: false });
  });
});
