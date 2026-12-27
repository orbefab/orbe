// Where the current of each link is drawn. The session says where each strip and leg runs, and the
// scene how each wire bends. A strip lies inside its breadboard, so its line is drawn on the board's
// face, right over the metal, where the parts on the board cover it as they cover the holes.

import { Vector3 } from "three";
import { type Line, lineOf, type Path, pathsOf } from "./current-flow";
import type { CurrentLink, SceneMessage, Vec3 } from "./protocol";
import { wireCurve } from "./wire-mesh";

/** How far above a breadboard's face a strip's line runs, in mm. */
const OVER_MM = 0.12;
/** How far from a corner a leg's line starts to round it, in mm. */
const ROUND_MM = 1.2;

export interface Course {
  readonly lines: readonly Line[];
  readonly paths: readonly Path[];
}

/** The part a ref belongs to, such as `@bb` for `@bb.a20`. */
export const partOf = (ref: string): string => ref.split(".")[0] as string;

/** The breadboards `links` run on, by ref. */
export const boardsOf = (links: readonly CurrentLink[]) => new Set(links.filter(({ kind }) => kind === "strip" || kind === "leg").map(({ ends }) => partOf(ends[0] as string)));

/** `points` with each corner rounded. */
function rounded(points: readonly Vec3[]): Vec3[] {
  return points.flatMap((point, k): Vec3[] => {
    const [prior, next] = [points[k - 1], points[k + 1]];
    if (prior === undefined || next === undefined) return [point];
    const at = new Vector3(...point);
    const [before, after] = [new Vector3(...prior).sub(at), new Vector3(...next).sub(at)];
    const room = Math.min(ROUND_MM, before.length() / 2, after.length() / 2);
    if (room < 0.05) return [];
    before.setLength(room).add(at);
    after.setLength(room).add(at);
    return [0, 0.25, 0.5, 0.75, 1].map((share) => before.clone().lerp(at, share).lerp(at.clone().lerp(after, share), share).toArray());
  });
}

/** The course of each link. */
export function courseOf({ built }: SceneMessage, links: readonly CurrentLink[]): Course {
  // The session gives a box for each part that stands in the scene by itself, in their order.
  const tops = built.instances.filter(({ path }) => !path.includes("."));
  const aligned = tops.length === built.boxes.length - built.wires.length;
  const faces = new Map(aligned ? tops.map(({ path }, k) => [`@${path}`, built.boxes[k]?.max[1] ?? 0]) : []);
  const ends: (readonly [Vec3, Vec3] | null)[] = [];
  const lines = links.map(({ kind, ends: refs, wire, points = [] }) => {
    const drawn = wire === undefined ? undefined : built.wires[wire];
    if (drawn !== undefined) {
      const [from, to] = drawn.ends.map(({ at }) => at) as [Vec3, Vec3];
      ends.push([from, to]);
      const bend = wireCurve(drawn.points).getSpacedPoints(Math.max(drawn.points.length * 4, 32));
      return lineOf([from, ...bend.map((at): Vec3 => at.toArray()), to]);
    }
    const [first, last] = [points[0], points[points.length - 1]];
    ends.push(first === undefined || last === undefined || points.length < 2 ? null : [first, last]);
    const face = kind === "pin" ? undefined : faces.get(partOf(refs[0] as string));
    return lineOf(rounded(face === undefined ? points : points.map(([x, y, z]): Vec3 => [x, Math.max(y, face + OVER_MM), z])));
  });
  return { lines, paths: pathsOf(links, ends, lines.map(({ length }) => length)) };
}

const from = new Vector3();
const to = new Vector3();
/** Puts the point `at` mm along `line` in `place`, and which way it goes there in `way`. */
export function along(line: Line, at: number, place: Vector3, way: Vector3): void {
  let k = 1;
  while (k < line.at.length - 1 && (line.at[k] as number) < at) k += 1;
  from.set(...(line.points[k - 1] as Vec3));
  to.set(...(line.points[k] as Vec3));
  const start = line.at[k - 1] as number;
  const span = (line.at[k] as number) - start;
  way.subVectors(to, from).normalize();
  place.lerpVectors(from, to, span === 0 ? 0 : Math.min(1, Math.max(0, (at - start) / span)));
}
