// Where the picture goes when cards cover part of the canvas. The canvas never resizes. The
// camera's view offset moves the picture, and shrinks it when it must, so the board the person
// was looking at sits in the middle of the room the cards leave. Picking stays exact, since a
// pointer unprojects through the same projection.

export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

/** A picture scaled by `scale` and moved so that a canvas point `u` lands at `scale * u - offset`. */
export interface Fit {
  readonly scale: number;
  readonly x: number;
  readonly y: number;
}

export const NO_FIT: Fit = { scale: 1, x: 0, y: 0 };

/** The least the picture shrinks to, so a board beside two wide rails is still a board. */
export const MIN_SCALE = 0.45;
/** Room kept around the board inside the free area, in CSS px. */
export const FIT_MARGIN = 16;

const inside = (a: Rect, b: Rect) => a.x >= b.x && a.y >= b.y && a.x + a.width <= b.x + b.width && a.y + a.height <= b.y + b.height;

/** The part of `a` inside `b`, or null when they do not meet. */
export function clip(a: Rect, b: Rect): Rect | null {
  const x = Math.max(a.x, b.x);
  const y = Math.max(a.y, b.y);
  const right = Math.min(a.x + a.width, b.x + b.width);
  const bottom = Math.min(a.y + a.height, b.y + b.height);
  return right > x && bottom > y ? { x, y, width: right - x, height: bottom - y } : null;
}

/** How to show `board`, the board's box on a `canvas` drawn with no offset, inside `free`. A
 * board already inside `free` stays where it is. Otherwise its middle moves to the middle of
 * `free`, shrunk as much as it must be to fit, down to {@link MIN_SCALE}. */
export function fitInto(canvas: Rect, board: Rect | null, free: Rect): Fit {
  const room = shrink(free);
  if (room.width <= 0 || room.height <= 0) return NO_FIT;
  // The board as the person sees it: a board zoomed past the canvas edges is only what shows.
  const seen = board === null ? null : clip(board, canvas);
  const target = seen ?? canvas;
  if (inside(target, room)) return NO_FIT;
  const scale = Math.max(MIN_SCALE, Math.min(1, room.width / target.width, room.height / target.height));
  const bx = target.x + target.width / 2;
  const by = target.y + target.height / 2;
  const fx = room.x + room.width / 2;
  const fy = room.y + room.height / 2;
  return { scale, x: scale * bx - fx, y: scale * by - fy };
}

/** Below this width or height, in CSS px, a gap between cards is no room for the board. */
export const MIN_ROOM_PX = 120;

/** The rooms inside `area` that no box in `covered` reaches: each rectangle whose sides lie on the
 * area's edges or the boxes', that no other such room holds. A card short of the rail's height
 * leaves room above or below it as well as beside it. */
export function freeRooms(area: Rect, covered: readonly Rect[]): Rect[] {
  const boxes = covered.map((box) => clip(box, area)).filter((box): box is Rect => box !== null);
  if (boxes.length === 0) return [area];
  const edges = (from: number, size: number, of: (box: Rect) => [number, number]) =>
    [...new Set([from, from + size, ...boxes.flatMap(of)])].sort((a, b) => a - b);
  const xs = edges(area.x, area.width, (box) => [box.x, box.x + box.width]);
  const ys = edges(area.y, area.height, (box) => [box.y, box.y + box.height]);
  const found: Rect[] = [];
  for (let i = 0; i < xs.length; i += 1) {
    for (let j = i + 1; j < xs.length; j += 1) {
      const x = xs[i] as number;
      const width = (xs[j] as number) - x;
      if (width < MIN_ROOM_PX) continue;
      for (let k = 0; k < ys.length; k += 1) {
        for (let l = k + 1; l < ys.length; l += 1) {
          const y = ys[k] as number;
          const height = (ys[l] as number) - y;
          if (height < MIN_ROOM_PX) continue;
          const rect = { x, y, width, height };
          if (boxes.every((box) => clip(rect, box) === null)) found.push(rect);
        }
      }
    }
  }
  return found.filter((rect, n) => !found.some((other, m) => m !== n && inside(rect, other) && !(inside(other, rect) && m > n)));
}

/** The fit that shows `board` largest in one of `rooms`, and of those the one that moves it
 * least, so a board that already fits stays put. `current`, the fit shown now, stays while the
 * board it shows still sits in a room, no room shows it larger and the board does not fit where
 * the camera drew it, so a card that grows or shrinks around the board leaves it where it is. */
export function bestFit(canvas: Rect, board: Rect | null, rooms: readonly Rect[], current: Fit = NO_FIT): Fit {
  const target = (board === null ? null : clip(board, canvas)) ?? canvas;
  const bx = target.x + target.width / 2;
  const by = target.y + target.height / 2;
  let best: { fit: Fit; moved: number } | null = null;
  for (const room of rooms) {
    const fit = fitInto(canvas, board, room);
    const moved = Math.hypot(fit.scale * bx - fit.x - bx, fit.scale * by - fit.y - by);
    if (best === null || fit.scale > best.fit.scale + 1e-3 || (Math.abs(fit.scale - best.fit.scale) <= 1e-3 && moved < best.moved)) best = { fit, moved };
  }
  if (best === null) return NO_FIT;
  const shown = { x: current.scale * target.x - current.x, y: current.scale * target.y - current.y, width: current.scale * target.width, height: current.scale * target.height };
  // A board that fits where the camera drew it goes back there.
  const keep = best.fit !== NO_FIT && current.scale >= best.fit.scale - 1e-3 && rooms.some((room) => inside(shown, shrink(room)));
  return keep ? current : best.fit;
}

const shrink = (room: Rect): Rect => ({ x: room.x + FIT_MARGIN, y: room.y + FIT_MARGIN, width: room.width - 2 * FIT_MARGIN, height: room.height - 2 * FIT_MARGIN });

/** One step of easing from `now` toward `to`, which lands once within half a pixel. */
export function easeFit(now: Fit, to: Fit, rate = 0.2): Fit {
  const step = (a: number, b: number, close: number) => (Math.abs(b - a) < close ? b : a + (b - a) * rate);
  return { scale: step(now.scale, to.scale, 0.002), x: step(now.x, to.x, 0.5), y: step(now.y, to.y, 0.5) };
}

/** The arguments of three.js `setViewOffset` that draw `fit` on a `width` by `height` canvas: a
 * full picture `scale` times the canvas, of which the canvas shows the window at the offset. */
export function viewOffset(fit: Fit, width: number, height: number): [number, number, number, number, number, number] {
  return [width * fit.scale, height * fit.scale, fit.x, fit.y, width, height];
}
