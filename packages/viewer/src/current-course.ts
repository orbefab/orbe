// Where the current of each link is drawn. The session says where each wire, strip and leg runs.
// A strip lies inside its breadboard, so its line is drawn on the board's face, right over the
// metal, where the parts on the board cover it as they cover the holes.

import { Vector3 } from "three";
import { type Line, lineOf, type Path, pathsOf } from "./current-flow";
import type { SceneMessage, Vec3 } from "./protocol";
import { wireCurve } from "./wire-mesh";

/** How far above a breadboard's face a strip's line runs, in mm. */
const OVER_MM = 0.12;
/** How far from a corner a leg's line starts to round it, in mm. */
const ROUND_MM = 1.2;

export interface Course {
  readonly lines: readonly Line[];
  readonly paths: readonly Path[];
  /** The path each link is in, or -1, and how far along it the link starts. */
  readonly on: readonly { readonly path: number; readonly from: number; readonly ahead: boolean }[];
  /** The colour of each link's wire, or null for one that is no wire. */
  readonly tints: readonly (string | null)[];
}

/** `points` with each corner rounded. */
function rounded(points: readonly Vec3[]): Vec3[] {
  const out: Vec3[] = [];
  const [before, at, after] = [new Vector3(), new Vector3(), new Vector3()];
  for (const [k, point] of points.entries()) {
    const [prior, next] = [points[k - 1], points[k + 1]];
    if (prior === undefined || next === undefined) {
      out.push(point);
      continue;
    }
    at.set(...point);
    before.set(...prior).sub(at);
    after.set(...next).sub(at);
    const room = Math.min(ROUND_MM, before.length() / 2, after.length() / 2);
    if (room < 0.05) continue;
    before.setLength(room).add(at);
    after.setLength(room).add(at);
    for (const share of [0, 0.25, 0.5, 0.75, 1]) {
      const [p, q] = [before.clone().lerp(at, share), at.clone().lerp(after, share)];
      out.push(p.lerp(q, share).toArray() as unknown as Vec3);
    }
  }
  return out;
}

/** The course of each link. `faces` gives the height of each breadboard's face, by its ref. */
export function courseOf(scene: SceneMessage, faces: ReadonlyMap<string, number>): Course {
  const links = scene.channels.currents ?? [];
  const lines = links.map((link, k) => {
    const points = scene.built.currents[k] ?? [];
    if (points.length < 2) return lineOf([]);
    if (link.kind === "wire") {
      if (points.length < 4) return lineOf(points);
      const bend = wireCurve(points.slice(1, -1)).getSpacedPoints(Math.max(points.length * 4, 32));
      return lineOf([points[0] as Vec3, ...bend.map((at) => at.toArray() as unknown as Vec3), points[points.length - 1] as Vec3]);
    }
    const face = faces.get((link.ends[0] as string).split(".")[0] as string);
    if (face === undefined || link.kind === "pin") return lineOf(rounded(points));
    return lineOf(rounded(points.map(([x, y, z]): Vec3 => [x, Math.max(y, face + OVER_MM), z])));
  });
  // The paths join by the places the session gave, which the lines above may have left.
  const joined = pathsOf(links, links.map((_, k) => ({ ...(lines[k] as Line), points: scene.built.currents[k] ?? [] })));
  const on = links.map(() => ({ path: -1, from: 0, ahead: true }));
  for (const [path, { steps }] of joined.entries()) for (const { link, from, ahead } of steps) on[link] = { path, from, ahead };
  const wires = [...scene.built.wires];
  const tints = links.map((link) => {
    if (link.kind !== "wire") return null;
    const at = wires.findIndex(({ between }) => link.ends.every((end, n) => end === `@${between[n]}`));
    return at === -1 ? null : (wires.splice(at, 1)[0]?.colour ?? null);
  });
  return { lines, paths: joined, on, tints };
}

const from = new Vector3();
const to = new Vector3();
/** Puts the point `at` mm along `line` in `place`, and which way it goes there in `way`. */
export function along(line: Line, at: number, place: Vector3, way: Vector3): void {
  let k = 1;
  while (k < line.at.length - 1 && (line.at[k] as number) < at) k += 1;
  from.fromArray(line.points[k - 1] as readonly number[] as number[]);
  to.fromArray(line.points[k] as readonly number[] as number[]);
  const start = line.at[k - 1] as number;
  const span = (line.at[k] as number) - start;
  way.subVectors(to, from).normalize();
  place.lerpVectors(from, to, span === 0 ? 0 : Math.min(1, Math.max(0, (at - start) / span)));
}
