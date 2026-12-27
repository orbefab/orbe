// Boxes that stand at any angle: whether two of them meet, and whether one hides a point.

import { type Matrix4, Vector3 } from "three";

/** A box by its middle, its three directions and half its size along each. */
export interface Solid {
  readonly middle: Vector3;
  readonly axes: readonly [Vector3, Vector3, Vector3];
  readonly half: readonly [number, number, number];
}

/** The box `size` large, its middle at `middle` of the frame `at`. */
export function solidOf(at: Matrix4, size: readonly number[], middle: readonly number[] = [0, 0, 0]): Solid {
  const axes = [0, 1, 2].map((k) => new Vector3().setFromMatrixColumn(at, k).normalize()) as [Vector3, Vector3, Vector3];
  return { middle: new Vector3(...(middle as [number, number, number])).applyMatrix4(at), axes, half: [0, 1, 2].map((k) => (size[k] as number) / 2) as [number, number, number] };
}

const X = new Vector3(1, 0, 0);
const Y = new Vector3(0, 1, 0);
const Z = new Vector3(0, 0, 1);
export function solidOfBox(min: Vector3, max: Vector3): Solid {
  return { middle: min.clone().add(max).multiplyScalar(0.5), axes: [X, Y, Z], half: [(max.x - min.x) / 2, (max.y - min.y) / 2, (max.z - min.z) / 2] };
}

const span = ({ axes, half }: Solid, along: Vector3) => half[0] * Math.abs(axes[0].dot(along)) + half[1] * Math.abs(axes[1].dot(along)) + half[2] * Math.abs(axes[2].dot(along));

/** How far `solid` reaches along the world's x, y and z. */
export function boundsOf(solid: Solid): { min: Vector3; max: Vector3 } {
  const reach = new Vector3(span(solid, X), span(solid, Y), span(solid, Z));
  return { min: solid.middle.clone().sub(reach), max: solid.middle.clone().add(reach) };
}

const between = new Vector3();
const across = new Vector3();
/** Whether `a` and `b` share more than a skin `by` mm deep. */
export function meet(a: Solid, b: Solid, by = 0.5): boolean {
  between.subVectors(b.middle, a.middle);
  const apart = (along: Vector3) => Math.abs(between.dot(along)) + by >= span(a, along) + span(b, along);
  for (const axis of a.axes) if (apart(axis)) return false;
  for (const axis of b.axes) if (apart(axis)) return false;
  for (const p of a.axes)
    for (const q of b.axes) {
      if (across.crossVectors(p, q).lengthSq() < 1e-6) continue;
      if (apart(across.normalize())) return false;
    }
  return true;
}

/** Whether a straight line from `from` toward `way` goes through `solid`. */
export function blocks({ middle, axes, half }: Solid, from: Vector3, way: Vector3): boolean {
  let [near, far] = [0.3, Number.POSITIVE_INFINITY];
  between.subVectors(middle, from);
  for (const [k, axis] of axes.entries()) {
    const [to, speed] = [between.dot(axis), way.dot(axis)];
    const reach = half[k] as number;
    if (Math.abs(speed) < 1e-9) {
      if (Math.abs(to) > reach) return false;
      continue;
    }
    const [a, b] = [(to - reach) / speed, (to + reach) / speed];
    near = Math.max(near, Math.min(a, b));
    far = Math.min(far, Math.max(a, b));
  }
  return near < far;
}
