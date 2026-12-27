// Looking at a build from under its floor: how far along that way the camera is, and what turns
// with it.
import { MathUtils, Vector3 } from "three";
import type { Box } from "./camera-frame";

/** The floor lies this far under the lowest mesh, so the two never share a depth. */
const FLOOR_MM = 0.5;
/** The height of the floor under a build. */
export const floorOf = (box: Box): number => box.min[1] - FLOOR_MM;

const middle = new Vector3();
/** How far above the floor `eye` stands, as a share of its distance from the build: 0 in the
 * floor's own plane, and less than 0 below it. The light, the shade and the floor all follow it,
 * so the picture is the same whichever way the camera came there. */
export function heightOver(box: Box, eye: Vector3): number {
  middle.set((box.min[0] + box.max[0]) / 2, floorOf(box), (box.min[2] + box.max[2]) / 2);
  return (eye.y - middle.y) / Math.max(eye.distanceTo(middle), 1);
}

/** How far the room and its lamp have turned about the line from left to right, in radians. They go
 * with the camera, by the front, so the side it looks at is always the lit one. */
export const roomTurn = (height: number): number => Math.PI * MathUtils.smoothstep(-height, -0.12, 0.34);
