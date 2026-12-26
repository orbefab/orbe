// The names in the picture: a ring on each hole, a line, and the hole's name beside it. They are
// worked out for every picture, so they stay with their holes and make room for each other.

import { type Camera, Vector3 } from "three";
import type { Rect } from "../view-fit";
import type { Mark } from "./guide";

/** A mark as this moment of its step shows it. */
export interface Shown {
  readonly mark: Mark;
  /** Its lead is in. */
  readonly full: boolean;
  /** From 0 to 1. */
  readonly show: number;
  /** Where the lead that is on its way here is, in the world. */
  readonly tip?: Vector3;
  /** From 0 to 1 while a ring goes out from a lead that just went in. */
  readonly pulse: number;
}

interface Spot extends Shown {
  x: number;
  y: number;
  /** The unit direction from the hole to its name. */
  dx: number;
  dy: number;
  readonly far: boolean;
  readonly tipAt?: readonly [number, number];
}
export interface Tag extends Spot {
  readonly width: number;
  cx: number;
  cy: number;
}

const HIGH = 26;
const FONT = '700 15px "Schibsted Grotesk", sans-serif';
const widths = new Map<string, number>();
let pen: CanvasRenderingContext2D | null = null;
function widthOf(text: string): number {
  let width = widths.get(text);
  if (width === undefined) {
    pen ??= document.createElement("canvas").getContext("2d");
    if (pen === null) return text.length * 9 + 18;
    pen.font = FONT;
    width = Math.ceil(pen.measureText(text).width) + 18;
    // Before the font is in, the width is another font's.
    if (document.fonts.check(FONT)) widths.set(text, width);
  }
  return width;
}

const point = new Vector3();
const toEye = new Vector3();

export function spots(list: readonly Shown[], camera: Camera, width: number, height: number): Spot[] {
  const px = (at: Vector3): [number, number] => {
    point.copy(at).project(camera);
    return [((point.x + 1) / 2) * width, ((1 - point.y) / 2) * height];
  };
  return list.map((shown) => {
    const { mark, tip } = shown;
    const [x, y] = px(mark.at);
    // A name stands on the board's near or far side of its hole, whichever is closer, and over a loose part's pin.
    const [a, b] = px(mark.at.clone().add(mark.loose ? new Vector3(0, 14, 0) : new Vector3(0, 2, mark.at.z > 0 ? 14 : -14)));
    const far = Math.hypot(a - x, b - y);
    const share = far === 0 ? 0 : Math.min(1, far / 6) / far;
    toEye.setFromMatrixPosition(camera.matrixWorld).sub(mark.at).normalize();
    return { ...shown, x, y, dx: (a - x) * share, dy: far === 0 ? -1 : (b - y) * share, far: !mark.loose && toEye.dot(mark.way) > -0.06, ...(tip === undefined ? {} : { tipAt: px(tip) }) };
  });
}

/** Where each name stands inside `room`. `mm` is how many px a millimetre is. */
export function layout(marks: readonly Spot[], room: Rect, mm: number): Tag[] {
  const tags: Tag[] = [];
  for (const spot of marks) {
    if (tags.some((tag) => tag.mark.say === spot.mark.say && Math.hypot(tag.x - spot.x, tag.y - spot.y) < 4)) continue;
    const width = widthOf(spot.mark.say);
    const wire = spot.mark.end !== undefined;
    const away = spot.mark.loose ? Math.max(36, mm * 12) : wire && spot.dy < 0 ? Math.max(42, mm * 17) : Math.max(34, mm * 10);
    tags.push({ ...spot, width, cx: spot.x + spot.dx * (away + Math.abs(spot.dx) * width * 0.4), cy: spot.y + spot.dy * away });
  }
  // Neighbours stand in one row, in the order of their holes, so no two lines cross.
  tags.sort((a, b) => a.x - b.x || a.y - b.y);
  const rows = tags.map((a) =>
    Math.abs(a.dy) < 0.75
      ? a.cy
      : tags.reduce((y, b) => (b.dy * a.dy > 0 && Math.abs(b.dy) >= 0.75 && a.mark.loose === b.mark.loose && Math.abs(b.x - a.x) < 130 && Math.abs(b.y - a.y) < 100 ? (a.dy > 0 ? Math.max : Math.min)(y, b.cy) : y), a.cy),
  );
  tags.forEach((tag, k) => {
    tag.cy = rows[k] as number;
  });
  for (let n = 0; n < 60; n += 1) {
    let moved = false;
    tags.forEach((a, i) => {
      for (const b of tags.slice(i + 1)) {
        const dx = (a.width + b.width) / 2 + 6 - Math.abs(b.cx - a.cx);
        const dy = HIGH + 6 - Math.abs(b.cy - a.cy);
        if (dx <= 0 || dy <= 0) continue;
        moved = true;
        // Two in one row part sideways, `a` always the left one. Others part up and down.
        if (dx < dy * 2.5 || Math.abs(a.cy - b.cy) < 2) {
          a.cx -= dx / 2;
          b.cx += dx / 2;
        } else {
          const down = b.cy >= a.cy ? 1 : -1;
          a.cy -= (down * dy) / 2;
          b.cy += (down * dy) / 2;
        }
      }
    });
    for (const tag of tags) {
      for (const { x, y } of marks) {
        const dx = tag.width / 2 + 9 - Math.abs(x - tag.cx);
        const dy = HIGH / 2 + 9 - Math.abs(y - tag.cy);
        if (dx <= 0 || dy <= 0) continue;
        tag.cy += (tag.cy >= y ? 1 : -1) * dy;
        moved = true;
      }
      tag.cx = Math.min(room.x + room.width - tag.width / 2 - 6, Math.max(room.x + tag.width / 2 + 6, tag.cx));
      tag.cy = Math.min(room.y + room.height - HIGH / 2 - 4, Math.max(room.y + HIGH / 2 + 4, tag.cy));
    }
    if (!moved) break;
  }
  return tags;
}

const escape = (text: string) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;");
const f = (x: number) => x.toFixed(1);

/** The names and rings as the inside of an SVG. */
export function paint(marks: readonly Spot[], tags: readonly Tag[], mm: number): string {
  const r = Math.max(4.5, mm * 1.25);
  let back = "";
  let front = "";
  for (const { x, y, full, far, show, tipAt, pulse } of marks) {
    if (tipAt !== undefined && !full && Math.hypot(tipAt[0] - x, tipAt[1] - y) < 260) back += `<path class="drop" opacity="${f(show)}" d="M${f(tipAt[0])} ${f(tipAt[1])}L${f(x)} ${f(y)}"/>`;
    back += `<circle class="ring" opacity="${f(show)}" cx="${f(x)}" cy="${f(y)}" r="${f(r)}"${far ? ' stroke-dasharray="3 3"' : ""}/>`;
    if (pulse > 0 && pulse < 1) back += `<circle class="ring" opacity="${f(1 - pulse)}" cx="${f(x)}" cy="${f(y)}" r="${f(r * (1 + 2.2 * pulse))}"/>`;
  }
  for (const { mark, x, y, cx, cy, width, show, full } of tags) {
    const long = Math.hypot(cx - x, cy - y) || 1;
    back += `<path class="line" opacity="${f(show)}" d="M${f(x + ((cx - x) / long) * r)} ${f(y + ((cy - y) / long) * r)}L${f(cx)} ${f(cy)}"/>`;
    front += `<g class="${full ? "tag full" : "tag"}" opacity="${f(show)}"><rect x="${f(cx - width / 2)}" y="${f(cy - HIGH / 2)}" width="${width}" height="${HIGH}" rx="${HIGH / 2}"/><text x="${f(cx)}" y="${f(cy + 5.2)}">${escape(mark.say)}</text></g>`;
  }
  return back + front;
}
