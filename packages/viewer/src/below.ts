// Looking at a build from below its table: which way the camera takes there, how low a drag may go,
// and how far along that way the picture is.
import { useSyncExternalStore } from "react";
import { MathUtils, Spherical, Vector3 } from "three";
import type { Box } from "./camera-frame";

/** The lowest the camera goes over a table that is closed, from straight up, in radians. */
export const EDGE = Math.PI / 2.2;
/** The lowest it goes through one that is open: almost straight up at the build. */
export const LOWEST = Math.PI - 0.08;
/** The lowest a camera at `polar` may go now. An open table never stops it, whichever way it comes.
 * A closed one eases it back up to the edge. */
export const lowestFrom = (polar: number, open: boolean): number => (open ? LOWEST : EDGE + Math.max(0, polar - EDGE) * 0.8);
/** How long the control takes from one side to the other, in seconds. */
export const SWING_S = 1.1;

/** Where the camera stands on the other side: as low as it stood high, and round the build's back, so
 * the far side stays at the top of the picture and left and right change places. That is how a
 * hand turns a page, and how a board's underside is printed, so it reads upright. */
export const across = (at: Spherical): Spherical => new Spherical(at.radius, Math.PI - at.phi, Math.PI - at.theta);

/** The point `t`, 0 to 1, of the way from `from` to `to`, around the nearer side. */
export function swingAt(from: Spherical, to: Spherical, t: number): Spherical {
  const eased = MathUtils.smootherstep(t, 0, 1);
  const turn = MathUtils.euclideanModulo(to.theta - from.theta + Math.PI, 2 * Math.PI) - Math.PI;
  return new Spherical(MathUtils.lerp(from.radius, to.radius, eased), MathUtils.lerp(from.phi, to.phi, eased), from.theta + turn * eased);
}

/** The height of the table under a build. */
export const tableOf = (box: Box): number => box.min[1] - 0.5;

const middle = new Vector3();
/** How far above the table `eye` stands, as a share of its distance from the build: 0 in the
 * table's own plane, and less than 0 below it. The light, the shade and the table all follow it,
 * so the picture is the same whether a drag or the control brought the camera there. */
export function heightOver(box: Box, eye: Vector3): number {
  middle.set((box.min[0] + box.max[0]) / 2, tableOf(box), (box.min[2] + box.max[2]) / 2);
  return (eye.y - middle.y) / Math.max(eye.distanceTo(middle), 1);
}

/** How far the room and its lamp have turned about the line from left to right, in radians. They go
 * with the camera, by the front, so the side it looks at is always the lit one. */
export const roomTurn = (height: number): number => Math.PI * MathUtils.smoothstep(-height, -0.12, 0.34);

/** How the table gives way, to choose from while it is a trial: only its lines stay, it opens
 * around the build, or it comes back behind the build as a backdrop. */
export const TABLES = ["lines", "window", "behind"] as const;
export type TableWay = (typeof TABLES)[number];

let current: TableWay | undefined;
const listeners = new Set<() => void>();

export function tableWay(): TableWay {
  const asked = new URLSearchParams(window.location.search).get("table");
  current ??= TABLES.find((each) => each === asked) ?? "lines";
  return current;
}

export function setTableWay(next: TableWay): void {
  current = next;
  for (const listener of listeners) listener();
}

export function useTableWay(): TableWay {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, tableWay);
}
