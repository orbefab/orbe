import type { FrameState } from "./protocol";

/** The wall time, in milliseconds, the speed reading spans: the simulated time the frames
 * advanced over the last this-many milliseconds of wall time. */
export const SPEED_WINDOW_MS = 2000;

/** The least wall time, in milliseconds, a reading spans before the page shows it. */
export const SPEED_MIN_SPAN_MS = 1000;

/** A hidden reading shows once the rate falls below this. */
const SHOW_BELOW = 0.99;
/** A shown reading hides once the rate reaches this, where it rounds to `1.00x`. */
const HIDE_AT = 0.995;

/** How fast a session plays, measured on the frames the page receives: the simulated time
 * they advanced over the wall time they took to arrive, across the last
 * {@link SPEED_WINDOW_MS} of wall time, or since play began when that is shorter.
 * A frame's own `ratio` covers one 16 ms tick, so on a scene whose ticks vary it reads near 1x
 * most of the time while the run as a whole is far behind. */
export class SpeedMeter {
  private samples: { wall: number; t_ps: number }[] = [];
  private shown = false;
  private label: string | null = null;

  /** Takes a frame's `state` and `t_ps`, and the wall time in milliseconds it arrived at, and
   * returns the speed label, such as `0.57x`, or `null`. The label shows while the session
   * plays below real time, once a reading spans {@link SPEED_MIN_SPAN_MS}. A
   * shown label stays until the rate rounds to `1.00x`, and a hidden one shows again below
   * `0.99x`, so a rate near 1x does not flicker. Any other state, or time going back, starts
   * the reading over. */
  read(state: FrameState, t_ps: number, wall: number): string | null {
    const last = this.samples.at(-1);
    const moving = state === "playing" && Number.isFinite(t_ps) && Number.isFinite(wall);
    if (!moving || (last !== undefined && (t_ps < last.t_ps || wall < last.wall))) {
      this.samples = [];
      this.shown = false;
      this.label = null;
      if (!moving) return null;
    }
    this.samples.push({ wall, t_ps });
    // Keep one sample at or before the window's start, so a reading spans the whole window
    // even when frames arrive seconds apart.
    while ((this.samples[1]?.wall ?? wall) <= wall - SPEED_WINDOW_MS) this.samples.shift();
    const first = this.samples[0] ?? { wall, t_ps };
    const span = wall - first.wall;
    if (span < SPEED_MIN_SPAN_MS) return this.label;
    const rate = (t_ps - first.t_ps) / 1e9 / span;
    this.shown = this.shown ? rate < HIDE_AT : rate < SHOW_BELOW;
    this.label = this.shown ? speedLabel(rate) : null;
    return this.label;
  }
}

/** `0.07x` for a rate under real time, or `<0.01x` below one hundredth. */
function speedLabel(rate: number): string {
  if (rate < 0.01) return "<0.01x";
  return `${rate.toFixed(2)}x`;
}
