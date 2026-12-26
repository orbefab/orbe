// A drag on a knob or a stick, from the screen to the values it asks for.

import { type Camera, Plane, Raycaster, Vector2, Vector3 } from "three";
import { clampParam, DragAngle, inCircle, stepped, stepsOf } from "./dial";
import { type DialBinding, drawnBox, type StickBinding } from "./draw";
import { clean, stepOf } from "./world";

/** The values a drag asks for with the pointer at a place, one per param. */
export type Motion = (clientX: number, clientY: number) => readonly number[];

/** How near the middle of a knob a press is a straight drag, in CSS px: a finger cannot go round
 * a point it covers. Farther out the drag goes round the knob. */
const ROUND_PX = 24;
/** How square to the view a knob must stand for a drag to go round it, as the cosine between
 * them. Seen from its side a knob has no round to go. */
const FACING = 0.35;
/** The turn of a straight drag, in radians per CSS px. The whole of a potentiometer is 200 px. */
const STRAIGHT = (1.5 * Math.PI) / 180;
/** The least drag that tilts a stick all the way, in CSS px. */
const TILT_PX = 48;
/** How far a pointer may move between down and up and still click, in CSS px. A drag begins past
 * it. */
export const CLICK_PX = 6;

/** What a drag needs to know of the view. */
export interface Eye {
  readonly canvas: HTMLElement;
  readonly camera: Camera;
}

/** Where a drag that has just gone past {@link CLICK_PX} began: that far from the press at (`x`,
 * `y`), so the part does not jump as it starts to move. */
function began(x: number, y: number, clientX: number, clientY: number): readonly [number, number] {
  const part = Math.min(1, CLICK_PX / Math.max(1, Math.hypot(clientX - x, clientY - y)));
  return [x + (clientX - x) * part, y + (clientY - y) * part];
}

/** `point`, in the world, as the page shows it, in client px. */
function onPage({ canvas, camera }: Eye, point: Vector3): Vector2 {
  const box = canvas.getBoundingClientRect();
  const at = point.clone().project(camera);
  return new Vector2(box.left + ((at.x + 1) / 2) * box.width, box.top + ((1 - at.y) / 2) * box.height);
}

/** How to read the pointer's angle about `dial`'s axis, right-handed, on the plane square to the
 * axis through `at`, a world point the press landed on. The angle is null when the pointer's ray
 * misses that plane. */
function angleAbout({ canvas, camera }: Eye, centre: Vector3, axis: Vector3, at: Vector3): (clientX: number, clientY: number) => number | null {
  const plane = new Plane().setFromNormalAndCoplanarPoint(axis, at);
  const middle = plane.projectPoint(centre, new Vector3());
  // Two directions square to the axis, with v a quarter turn from u about it.
  const u = new Vector3(1, 0, 0).cross(axis);
  if (u.lengthSq() < 1e-6) u.set(0, 1, 0).cross(axis);
  u.normalize();
  const v = new Vector3().crossVectors(axis, u);
  const ray = new Raycaster();
  const hit = new Vector3();
  return (clientX, clientY) => {
    const box = canvas.getBoundingClientRect();
    ray.setFromCamera(new Vector2(((clientX - box.left) / box.width) * 2 - 1, -((clientY - box.top) / box.height) * 2 + 1), camera);
    if (ray.ray.intersectPlane(plane, hit) === null) return null;
    hit.sub(middle);
    return Math.atan2(hit.dot(v), hit.dot(u));
  };
}

/** A drag on `dial` from its value `from`, pressed at `at` in the world and (`x`, `y`) on the
 * page. It goes round the knob, and nearer the middle or on a knob seen from its side it goes
 * straight, where right or up is more. */
export function turnBy(eye: Eye, dial: DialBinding, from: number, at: Vector3, x: number, y: number): Motion {
  const { param, perStep } = dial;
  const step = stepOf(param);
  const radians = (value: number) => ((value - from) / step) * perStep;
  const ends = dial.sweep === undefined ? [] : [radians(clampParam(param, Number.NEGATIVE_INFINITY)), radians(clampParam(param, Number.POSITIVE_INFINITY))];
  const centre = dial.node.getWorldPosition(new Vector3());
  const axis = dial.axis.clone().transformDirection((dial.node.parent ?? dial.node).matrixWorld);
  const facing = Math.abs(axis.dot(eye.camera.getWorldDirection(new Vector3())));
  const middle = new Plane().setFromNormalAndCoplanarPoint(axis, at).projectPoint(centre, new Vector3());
  const angleAt = angleAbout(eye, centre, axis, at);
  const start = facing >= FACING && onPage(eye, middle).distanceTo(new Vector2(x, y)) >= ROUND_PX ? angleAt(x, y) : null;
  const travelled = new DragAngle(start ?? 0, ...ends);
  const value = (turned: number) => [clean(clampParam(param, from + stepsOf(turned, perStep) * step))];
  if (start !== null) {
    let last = [from];
    return (clientX, clientY) => {
      const angle = angleAt(clientX, clientY);
      if (angle !== null) last = value(travelled.to(angle));
      return last;
    };
  }
  let last: readonly [number, number] | undefined;
  return (clientX, clientY) => {
    const [lastX, lastY] = last ?? began(x, y, clientX, clientY);
    const more = clientX - lastX - (clientY - lastY);
    last = [clientX, clientY];
    return value(travelled.by(more * STRAIGHT));
  };
}

/** A drag on `stick` from its values `from`, pressed at (`x`, `y`) on the page. The stick leans the
 * way the drag goes on the page, and is all the way over once the drag is as long as its cap's own
 * travel, or {@link TILT_PX}. */
export function tiltBy(eye: Eye, stick: StickBinding, from: readonly number[], x: number, y: number): Motion {
  const { node, tilts } = stick;
  const frame = (node.parent ?? node).matrixWorld;
  const foot = node.getWorldPosition(new Vector3());
  const head = drawnBox(node).getCenter(new Vector3());
  const axes = tilts.map(({ axis }) => axis.clone().transformDirection(frame));
  const [a, b] = axes as [Vector3, Vector3];
  const up = new Vector3().crossVectors(a, b).normalize();
  const tall = head.sub(foot).dot(up);
  if (tall < 0) up.negate();
  const flat = (column: number) => {
    const along = new Vector3().setFromMatrixColumn(eye.camera.matrixWorld, column);
    return along.addScaledVector(up, -along.dot(up)).normalize();
  };
  const [right, away] = [flat(0), flat(1)];
  const travel = foot.clone().addScaledVector(right, Math.abs(tall) * Math.sin((tilts[0].sweep as number) / 2));
  const full = Math.max(TILT_PX, onPage(eye, foot).distanceTo(onPage(eye, travel)));
  const start = tilts.map(({ middle, half }, k) => ((from[k] ?? middle) - middle) / half) as [number, number];
  // A turn right-handed about the axis leans the cap along the axis crossed with up.
  const lean = axes.map((axis) => new Vector3().crossVectors(axis, up));
  let origin: readonly [number, number] | undefined;
  return (clientX, clientY) => {
    origin ??= began(x, y, clientX, clientY);
    const moved = new Vector3().addScaledVector(right, (clientX - origin[0]) / full).addScaledVector(away, (origin[1] - clientY) / full);
    const held = inCircle(start[0] + moved.dot(lean[0] as Vector3), start[1] + moved.dot(lean[1] as Vector3));
    return tilts.map(({ param, middle, half }, k) => stepped(param, middle + half * (held[k] ?? 0)));
  };
}
