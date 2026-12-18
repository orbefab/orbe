// A finger on a screen's glass: the pointer's place on the glass as a pixel of the panel, and
// the `press` and `release` commands a drag becomes. The session lands each report of a touch
// controller at least its report period after the one before, and the page sends a move only
// once the previous report has landed, so a drag is one report a period and never floods the
// session.

import type { Command, Ref, Reply } from "./protocol";

/** A pixel of a screen's image, from 0 at the left and top. */
export interface Pixel {
  readonly x: number;
  readonly y: number;
}

/** The pixel a pointer at texture coordinates `(u, v)` on a screen's glass touches, or null off
 * the glass. [`planarUv`](./screen.ts) maps u with +x and v down from +y across the glass node,
 * and the image's first row at v = 0, so the pixel is column ⌊u · width⌋ and row ⌊v · height⌋.
 * A point outside the image, or on a pixel the image leaves transparent, such as a round panel's
 * corners, is off the glass. `rgba` is the image the glass shows, four bytes a pixel, rows top to
 * bottom. */
export function glassPixel(u: number, v: number, width: number, height: number, rgba: Uint8Array): Pixel | null {
  if (!(u >= 0 && u < 1 && v >= 0 && v < 1)) return null;
  const x = Math.min(Math.floor(u * width), width - 1);
  const y = Math.min(Math.floor(v * height), height - 1);
  const alpha = rgba[(y * width + x) * 4 + 3];
  return alpha === undefined || alpha === 0 ? null : { x, y };
}

/** Where the finger is: on a pixel, or lifted. */
export type Finger = Pixel | null;

const same = (a: Finger, b: Finger) => a === b || (a !== null && b !== null && a.x === b.x && a.y === b.y);

/** Turns a pointer's finger on one touch controller into commands. The page says where the
 * finger is with `want` as often as the pointer moves, and sends whatever `next` gives.
 *
 * - One command is in flight at a time. `replied` ends it.
 * - A finger put down or lifted goes at once, so a tap is never lost. The session lands it a
 *   report period after the report before, which can be after now.
 * - A move goes only once the session's time has reached the last report's landing, and only
 *   the newest place goes. So the session holds at most one report ahead of now, and a paused
 *   session takes no further moves until time runs. */
export class TouchPacer {
  private wanted: Finger = null;
  private sent: Finger = null;
  private before: Finger = null;
  private busy = false;
  private landedPs = Number.NEGATIVE_INFINITY;

  constructor(readonly ref: Ref) {}

  want(finger: Finger): void {
    this.wanted = finger;
  }

  /** True while the finger is down, or a command for it is still in flight. */
  get active(): boolean {
    return this.busy || this.sent !== null || this.wanted !== null;
  }

  /** The command to send at the session's time `nowPs`, or null when nothing goes yet. */
  next(nowPs: number): Command | null {
    if (this.busy || same(this.wanted, this.sent)) return null;
    const finger = this.wanted;
    if (finger !== null && this.sent !== null && nowPs < this.landedPs) return null;
    this.before = this.sent;
    this.sent = finger;
    this.busy = true;
    return finger === null ? { cmd: "release", ref: this.ref } : { cmd: "press", ref: this.ref, x: finger.x, y: finger.y };
  }

  /** Ends the command in flight with its reply, null when it never arrived. A refused command
   * leaves the finger where it was before it, and the page's next `want` tries again, so a
   * refusal is not retried on every frame. */
  replied(reply: Reply | null): void {
    this.busy = false;
    if (reply === null || !reply.ok) {
      this.sent = this.before;
      this.wanted = this.before;
      return;
    }
    // A reply gives times in ms, and frames in picoseconds.
    const landed = (reply.data as { landed_ms?: unknown } | undefined)?.landed_ms;
    if (typeof landed === "number") this.landedPs = Math.round(landed * 1e9);
  }
}

/** How long a finger on a part waits before it acts, in ms. Two fingers seldom land together, so
 * a second one that lands within this makes the pair a camera move, with nothing sent. */
export const GRACE_MS = 120;

/** Holds back what one pointer does to a part, a press, a touch on a glass or a dial's turn,
 * while a finger's grace runs. A mouse never waits. Only the latest act waits: each is the whole
 * of where the pointer is, so a later one replaces an earlier one. */
export class Grace {
  private state: "waiting" | "open" | "dropped";
  private queued: (() => void) | null = null;
  private readonly timer: ReturnType<typeof setTimeout> | undefined;

  constructor(wait: boolean, ms = GRACE_MS) {
    this.state = wait ? "waiting" : "open";
    this.timer = wait ? setTimeout(() => this.open(), ms) : undefined;
  }

  /** Whether nothing has gone yet, and a drop would leave the session as it was. */
  get waiting(): boolean {
    return this.state === "waiting";
  }

  /** Runs `act` now once the grace is over, else keeps it to run when it ends. Nothing runs
   * after a drop. */
  run(act: () => void): void {
    if (this.state === "open") act();
    else if (this.state === "waiting") this.queued = act;
  }

  /** Ends the grace now and runs what waited, as a lift does, so a quick tap is never lost. */
  open(): void {
    if (this.state !== "waiting") return;
    clearTimeout(this.timer);
    this.state = "open";
    const act = this.queued;
    this.queued = null;
    act?.();
  }

  /** Ends the grace with nothing run, for a second finger. */
  drop(): void {
    clearTimeout(this.timer);
    this.queued = null;
    this.state = "dropped";
  }
}
