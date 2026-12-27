// What a hand does to a part that turns or tilts, such as a knob display's ring, a potentiometer or
// a joystick: a drag becomes an angle or a tilt, that becomes whole steps of the param that poses
// the part, and those go as the `set` the param's `-` and `+` controls send. The page sends the
// value the drag has reached, not each step, so a fast drag neither drops nor repeats a step, and
// the session turns a counted part toward that count at its own pace.

import type { Command, LiveParam, Ref, Reply } from "./protocol";
import { clean, stepOf } from "./world";

const TAU = 2 * Math.PI;

/** `radians` wrapped into `(-π, π]`. */
function wrap(radians: number): number {
  const wrapped = ((((radians + Math.PI) % TAU) + TAU) % TAU) - Math.PI;
  return wrapped === -Math.PI ? Math.PI : wrapped;
}

/** The angle a drag has turned a part, unwrapped across whole turns and held between `low` and
 * `high`, where the part stops. A drag that goes on past an end turns the part back as soon as it
 * comes back, as a real knob slips under a finger. */
export class DragAngle {
  private total = 0;

  constructor(
    private last: number,
    private readonly low = Number.NEGATIVE_INFINITY,
    private readonly high = Number.POSITIVE_INFINITY,
  ) {}

  /** The pointer is at `angle` about the part's axis, right-handed, in radians. A step between two
   * readings is taken the short way round, so a turn of more than half a revolution between two
   * pointer moves reads backwards. */
  to(angle: number): number {
    const moved = wrap(angle - this.last);
    this.last = angle;
    return this.by(moved);
  }

  /** The drag turned the part `radians` more. */
  by(radians: number): number {
    this.total = Math.min(this.high, Math.max(this.low, this.total + radians));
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
  const step = stepOf(param);
  let held = value;
  if (param.max !== undefined) held = Math.min(held, param.max);
  if (param.below !== undefined) held = Math.min(held, param.below - step);
  if (param.min !== undefined) held = Math.max(held, param.min);
  if (param.above !== undefined) held = Math.max(held, param.above + step);
  return held;
}

/** The value of `param` nearest `value` that is a whole number of steps, inside its bounds. */
export function stepped(param: LiveParam, value: number): number {
  const step = stepOf(param);
  return clean(clampParam(param, stepsOf(value, step) * step));
}

/** `value` of `param` as a label beside the part shows it, with as many decimals as a step has, so
 * it keeps its width as it changes. */
export function shownParam(param: LiveParam, value: number): string {
  return value.toFixed(Math.max(0, Math.ceil(-Math.log10(stepOf(param)))));
}

/** How far a knob with two ends turns, or null for a param that is no such knob. */
export function knobRange(param: LiveParam): { readonly low: number; readonly high: number } | null {
  if (!param.ref.endsWith(".position")) return null;
  const step = stepOf(param);
  const low = param.min ?? (param.above === undefined ? undefined : param.above + step);
  const high = param.max ?? (param.below === undefined ? undefined : param.below - step);
  return low === undefined || high === undefined ? null : { low, high };
}

/** What a knob says of itself: how far it is turned up, or its own number when it has no ends. */
export function knobText(param: LiveParam, value: number): string {
  const range = knobRange(param);
  return range === null ? shownParam(param, value) : `${Math.round(((value - range.low) / (range.high - range.low)) * 100)} %`;
}

/** The least wall time between two `set`s of one param, in ms. About 33 a second look like one
 * smooth turn, and each one makes the engine solve the circuit again. */
export const SET_MS = 30;

/** The `set` commands one param's drags become. The page says the value a drag has reached with
 * `want` as often as the pointer moves, and sends whatever `next` gives.
 *
 * - One `set` is in flight at a time, and `replied` ends it. The next goes at least {@link SET_MS}
 *   after it went.
 * - Only the newest value goes, and only when it differs from the one the circuit has, so a drag
 *   sends at most one `set` per change of value and never floods the session. */
export class DialPacer {
  private wanted: number | null = null;
  private sent: number | null = null;
  private before: number | null = null;
  private settles: (() => void)[] = [];
  /** The value the last drag started from. */
  from = 0;
  private busy = false;
  private sentAt = Number.NEGATIVE_INFINITY;
  /** The page's frame when the last reply came, from before that `set`. */
  private older: unknown = null;

  /** `rest` is where the part springs back to when a hand lets go. A `set` away from it carries it,
   * so the session springs the part back when this page goes away in the middle of a drag. */
  constructor(
    readonly param: LiveParam,
    private readonly rest?: number,
  ) {}

  /** What the hand asks for, or null before the first drag. */
  get value(): number | null {
    return this.wanted;
  }

  /** The value a `set` in flight, or one still to go, asks for, which the session's frames may not
   * show yet, else null. */
  get pending(): number | null {
    return this.busy || this.wanted !== this.sent ? this.wanted : null;
  }

  /** Starts a drag from `shown`, the value the session shows now, and gives the value it starts
   * from, which is the pending one when there is one. */
  start(shown: number): number {
    const { pending } = this;
    this.from = pending ?? shown;
    if (pending !== null) return pending;
    this.sent = shown;
    this.before = shown;
    this.wanted = shown;
    return shown;
  }

  want(value: number): void {
    this.wanted = clampParam(this.param, value);
  }

  /** How long until the next `set` may go, in ms from `now`, or null when none waits for the
   * clock. */
  waits(now: number): number | null {
    if (this.busy || this.wanted === null || this.wanted === this.sent) return null;
    return Math.max(0, this.sentAt + SET_MS - now);
  }

  next(now: number): Extract<Command, { cmd: "set"; ref: Ref }> | null {
    if (this.waits(now) !== 0) return null;
    this.before = this.sent;
    this.sent = this.wanted;
    this.sentAt = now;
    this.busy = true;
    const value = this.sent as number;
    return { cmd: "set", ref: this.param.ref, value, ...(this.rest === undefined || value === this.rest ? {} : { rest: this.rest }) };
  }

  /** `frame` shows the param at `value`. True when something else moved it there, such as `orbe
   * set`: that is then the value the next one starts from, so the hand's next move goes even where
   * the hand asked for the same value before. */
  shows(value: number, frame: unknown): boolean {
    if (this.sent === null || this.pending !== null || frame === this.older || value === this.sent) return false;
    this.sent = value;
    this.wanted = value;
    return true;
  }

  /** Ends the `set` in flight with its reply, null when it never arrived, on a page that still shows
   * `frame`. A refused `set` leaves the value where it was before it. A value asked for since still
   * goes, such as the middle a stick springs back to. */
  replied(reply: Reply | null, frame: unknown = null): void {
    this.busy = false;
    this.older = frame;
    if (reply === null || !reply.ok) {
      if (this.wanted === this.sent) this.wanted = this.before;
      this.sent = this.before;
    }
    if (this.pending === null) for (const settle of this.settles.splice(0)) settle();
  }

  /** Resolves once the session has the value a drag reached. */
  settled(): Promise<void> {
    return this.pending === null ? Promise.resolve() : new Promise((settle) => this.settles.push(settle));
  }
}

/** A tilt to each side, from -1 to 1 on each axis, held inside the circle a stick's housing leaves
 * it. */
export function inCircle(x: number, y: number): readonly [number, number] {
  const far = Math.max(1, Math.hypot(x, y));
  return [x / far, y / far];
}
