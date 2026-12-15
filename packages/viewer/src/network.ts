import type { NetworkLine, NetworkText } from "./protocol";

/** The most network lines a page holds. A frame sends at most this many. */
export const NETWORK_HOLD = 256;

/** Shown above the kept lines when earlier lines were dropped. */
export const NETWORK_TRIMMED = "earlier lines trimmed";

/** The network lines a page shows, and how far it has read. */
export interface NetworkView {
  readonly lines: readonly NetworkLine[];
  /** How many of the session's network lines this view has caught up to. */
  readonly end: number;
  /** True when `lines` leaves out earlier lines, so the card says {@link NETWORK_TRIMMED}. */
  readonly trimmed: boolean;
}

export const EMPTY_NETWORK: NetworkView = { lines: [], end: 0, trimmed: false };

/** Applies one frame's network update. A `from` other than `view.end`, or `replace`, drops what
 * the page shows and keeps `lines`. The page then holds at most {@link NETWORK_HOLD} lines, and
 * `trimmed` is set when that cut, or the frame, left earlier lines out. */
export function applyNetwork(view: NetworkView, update: NetworkText): NetworkView {
  const replace = update.replace === true || update.from !== view.end;
  let lines = replace ? update.lines : [...view.lines, ...update.lines];
  let trimmed = replace ? update.trimmed === true : view.trimmed;
  if (lines.length > NETWORK_HOLD) {
    lines = lines.slice(lines.length - NETWORK_HOLD);
    trimmed = true;
  }
  return { lines, end: update.from + update.lines.length, trimmed };
}

/** The `network` a late listener should see: the lines this page still holds, as one replace.
 * Absent when it holds none. */
export function networkReplay(view: NetworkView): NetworkText | undefined {
  if (view.lines.length === 0) return undefined;
  const update: NetworkText = { from: view.end - view.lines.length, lines: view.lines, replace: true };
  return view.trimmed ? { ...update, trimmed: true } : update;
}

/** A line's time, in seconds to the millisecond, such as `1.234 s`. */
export function lineTime(t_ps: number): string {
  return `${(t_ps / 1e12).toFixed(3)} s`;
}
