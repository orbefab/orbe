// Whether a device draws a turning view quickly enough, from when its pictures came.

/** How many pictures are judged at a time, about a second of turning. A device that starts a turn
 * late, or stops for a moment, still keeps up over that many. */
const JUDGED = 60;
/** The time between two pictures at 60 a second, in ms. */
const TICK_MS = 1000 / 60;
/** How much slower than the screen the pictures may come on average. */
const SLACK = 1.1;
/** The most one picture counts for, in ms, so one long stop is not a slow device. */
const STOP_MS = 50;
/** How long the view stays still before it is at rest, in ms. */
const REST_MS = 150;
/** How long after a slow device was tried in full it is tried again, in ms. */
const RETRY_MS = 10_000;

/** The time between two pictures the screen shows, in ms: at 30 a second when nine in ten of `gaps`
 * are that long, and else at 60. */
function screen(gaps: readonly number[]): number {
  const quick = [...gaps].sort((a, b) => a - b)[Math.floor(gaps.length / 10)] ?? 0;
  return quick < 30 ? TICK_MS : 2 * TICK_MS;
}

/** Says for each picture whether to draw it with fewer pixels: while the view moves, on a device
 * that is slow. A turn only ever goes from sharp to soft. The way back is found at rest, where
 * the same picture is drawn in full a second long and nobody sees it. A phone that saves power
 * shows 30 pictures a second however few pixels they have, so its first soft turn tells, and the
 * next ones are sharp. */
export class Pace {
  private slow = false;
  private turning = false;
  /** The time between two pictures the screen can show, in ms, as far as is known. */
  private tick = TICK_MS;
  private gaps: number[] = [];
  private last = 0;
  private moved = Number.NEGATIVE_INFINITY;
  private retry = Number.NEGATIVE_INFINITY;
  /** Whether the last picture asked for this one, so that the time between them is the device's. */
  private asked = false;

  /** A picture at `now`, in ms, of a view that `moves` since the one before. `again` asks for the
   * next picture at once. */
  picture(now: number, moves: boolean): { readonly soft: boolean; readonly again: boolean } {
    if (moves) this.moved = now;
    const turning = now - this.moved < REST_MS;
    if (this.asked) this.gaps.push(now - this.last);
    this.last = now;
    if (this.slow && turning !== this.turning) {
      // What a soft turn cannot beat, the screen cannot show.
      if (!turning && this.gaps.length >= JUDGED / 2) this.tick = screen(this.gaps);
      this.gaps = [];
    }
    this.turning = turning;
    if (this.gaps.length >= JUDGED && !(this.slow && turning)) {
      this.tick = Math.min(this.tick, screen(this.gaps));
      const mean = this.gaps.reduce((sum, gap) => sum + Math.min(gap, STOP_MS), 0) / this.gaps.length;
      this.slow = mean > SLACK * this.tick;
      this.gaps = [];
      if (!turning) this.retry = now + RETRY_MS;
    }
    this.asked = turning || (this.slow && now >= this.retry);
    return { soft: this.slow && turning, again: this.asked };
  }
}
