// Looking at a build from below its table: which way the camera takes there, how hard a drag has to
// push to pass the table's edge, and how far along that way the picture is.
import { useSyncExternalStore } from "react";
import { MathUtils, Spherical, Vector3 } from "three";
import type { Box } from "./camera-frame";

/** The lowest a drag takes the camera before it meets the table, from straight up, in radians. */
export const EDGE = Math.PI / 2.2;
/** The lowest it goes once it is past the table: almost straight up at the build. */
export const LOWEST = Math.PI - 0.08;
/** How far the edge gives while a drag pushes on it, in radians. The table starts to fade there,
 * which says that there is a way through. */
const GIVE = 0.07;
/** How long the control takes from one side to the other, in seconds. */
export const SWING_S = 1.1;

/** How many px of drag past the edge open the way. A drag that comes from above has a long way to
 * go with a mouse and never gets through with a finger, whose swipes are long. One that starts at
 * the edge means it. A page that scrolls has only the control. */
export function pushFor(finger: boolean, fromEdge: boolean, page: boolean): number {
  if (page) return Number.POSITIVE_INFINITY;
  if (fromEdge) return finger ? 60 : 40;
  return finger ? Number.POSITIVE_INFINITY : 160;
}

/** Where the edge stands while a drag has pushed `push` of the `need` px that open it. */
export const edgeAt = (push: number, need: number): number => EDGE + (Number.isFinite(need) ? GIVE * Math.sqrt(Math.min(1, push / need)) : 0);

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
