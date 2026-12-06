// A ring a person turns by dragging around it, such as a knob display's detent ring: the angle the
// pointer travels about the ring's axis becomes whole steps of the param that turns it, sent as the
// `set` the param's `-` and `+` controls send. The page sends the count the drag has reached, not
// each step, so a fast drag neither drops nor repeats a step, and the session turns the part toward
// that count at its own pace.

import type { Command, LiveParam, Reply } from "./protocol";

const TAU = 2 * Math.PI;

/** `radians` wrapped into `(-π, π]`. */
function wrap(radians: number): number {
  const wrapped = ((((radians + Math.PI) % TAU) + TAU) % TAU) - Math.PI;
  return wrapped === -Math.PI ? Math.PI : wrapped;
}

/** The angle a drag has travelled about the ring's axis, unwrapped across whole turns. Each
 * `to` is the pointer's angle about the axis, right-handed, in radians. A step between two
 * readings is taken the short way round, so a turn of more than half a revolution between two
 * pointer moves reads backwards. */
export class DragAngle {
  private last: number;
  private total = 0;

  constructor(from: number) {
    this.last = from;
  }

  to(angle: number): number {
    this.total += wrap(angle - this.last);
    this.last = angle;
    return this.total;
  }
}

/** The whole steps `travelled` radians make at `perStep` radians a step, rounded to the nearest,
 * so a step goes once the pointer is past half of it. */
export function stepsOf(travelled: number, perStep: number): number {
  const steps = Math.round(travelled / perStep);
  return steps === 0 ? 0 : steps;
}

/** `value` held inside the param's bounds, a step inside an exclusive one. */
export function clampParam(param: LiveParam, value: number): number {
  const step = param.step ?? 1;
  let held = value;
  if (param.max !== undefined) held = Math.min(held, param.max);
  if (param.below !== undefined) held = Math.min(held, param.below - step);
  if (param.min !== undefined) held = Math.max(held, param.min);
  if (param.above !== undefined) held = Math.max(held, param.above + step);
  return held;
}

/** The `set` commands one dial's drags become. The page says the count a drag has reached with
 * `want` as often as the pointer moves, and sends whatever `next` gives.
 *
 * - One `set` is in flight at a time. `replied` ends it.
 * - Only the newest count goes, and only when it differs from the last one sent, so a drag sends
 *   at most one `set` per change of count and never floods the session. */
export class DialPacer {
  private wanted: number | null = null;
  private sent: number | null = null;
  private before: number | null = null;
  private busy = false;

  constructor(readonly param: LiveParam) {}

  /** The count of the `set` in flight, which the session's frames may not show yet, else null. */
  get pending(): number | null {
    return this.busy ? this.sent : null;
  }

  /** Starts a drag from `value`, the count the session shows now. */
  start(value: number): void {
    this.sent = value;
    this.before = value;
    this.wanted = value;
  }

  want(value: number): void {
    this.wanted = clampParam(this.param, value);
  }

  next(): Command | null {
    if (this.busy || this.wanted === null || this.wanted === this.sent) return null;
    this.before = this.sent;
    this.sent = this.wanted;
    this.busy = true;
    return { cmd: "set", ref: this.param.ref, value: this.wanted };
  }

  /** Ends the `set` in flight with its reply, null when it never arrived. A refused `set` leaves
   * the count where it was before it, and the next change of count tries again. */
  replied(reply: Reply | null): void {
    this.busy = false;
    if (reply === null || !reply.ok) {
      this.sent = this.before;
      this.wanted = this.before;
    }
  }
}
