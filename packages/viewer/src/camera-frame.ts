// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
// Where the cameras sit to frame a box, in the viewer's world: mm, +Y up.

import type { Vec3 } from "./protocol";

/** An axis-aligned box in the viewer's world. */
export interface Box {
  readonly min: Vec3;
  readonly max: Vec3;
}

/** The lens and the angle the tilted camera takes. A look may set its own. */
export const lens = { fov: 30, tilt: 40, azimuth: -35 };
export const MIN_DISTANCE_MM = 28;
export const TOP_VIEW_ZOOM = 7;
// Off straight down, from the front left. A connector's opening faces -X in the part frame,
// so the camera sits in front of that opening, and lower than an overhead view.
const CAMERA_DISTANCE_MM = 110;
const FRAME_INSET_PX = 56;
// On a phone the inset would leave a board too small to press, so a picture up to this wide keeps
// a twentieth of its width clear on each side.
const PHONE_PX = 480;
const PHONE_SPAN = 0.9;
// Top-view zoom treats the whole scene's span as at least this wide, so a small scene stays
// readable without filling the view. The span is every drawn box together, not one part.
const MIN_FRAME_MM = 16;

const tilt = () => (lens.tilt * Math.PI) / 180;
const azimuth = () => (lens.azimuth * Math.PI) / 180;
const TOP_CAMERA_Y = 400;

export type CameraMode = "tilted" | "top";

export interface Viewport {
  readonly width: number;
  readonly height: number;
}

export type CameraView =
  | { readonly mode: "tilted"; readonly target: Vec3; readonly distance: number }
  | { readonly mode: "top"; readonly target: Vec3; readonly zoom: number };

interface Basis {
  readonly back: Vec3;
  readonly right: Vec3;
  readonly up: Vec3;
}

function basis(): Basis {
  const back: Vec3 = [Math.sin(tilt()) * Math.sin(azimuth()), Math.cos(tilt()), Math.sin(tilt()) * Math.cos(azimuth())];
  const raw: Vec3 = [back[2], 0, -back[0]];
  const length = Math.hypot(raw[0], raw[1], raw[2]);
  const right: Vec3 = [raw[0] / length, raw[1] / length, raw[2] / length];
  const up: Vec3 = [
    back[1] * right[2] - back[2] * right[1],
    back[2] * right[0] - back[0] * right[2],
    back[0] * right[1] - back[1] * right[0],
  ];
  return { back, right, up };
}

function dot(a: Vec3, b: Vec3): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}

function corners(box: Box): Vec3[] {
  const points: Vec3[] = [];
  for (const x of [box.min[0], box.max[0]]) {
    for (const y of [box.min[1], box.max[1]]) {
      for (const z of [box.min[2], box.max[2]]) {
        points.push([x, y, z]);
      }
    }
  }
  return points;
}

export function tiltedOffset(): Vec3 {
  const horizontal = CAMERA_DISTANCE_MM * Math.sin(tilt());
  return [horizontal * Math.sin(azimuth()), CAMERA_DISTANCE_MM * Math.cos(tilt()), horizontal * Math.cos(azimuth())];
}

/** The width and height of the picture the scene may fill. */
function usable({ width, height }: Viewport): Viewport {
  return {
    width: Math.max(width - 2 * FRAME_INSET_PX, Math.min(width, PHONE_PX) * PHONE_SPAN),
    height: Math.max(height - 2 * FRAME_INSET_PX, height / 2),
  };
}

export function cameraPosition(view: CameraView): Vec3 {
  if (view.mode === "top") {
    return [view.target[0], TOP_CAMERA_Y, view.target[2]];
  }
  const { back } = basis();
  return [
    view.target[0] + back[0] * view.distance,
    view.target[1] + back[1] * view.distance,
    view.target[2] + back[2] * view.distance,
  ];
}

/** The box around every box. An empty scene is a point at the origin, so a floor or a light
 * placed from it is not NaN. */
export function union(boxes: readonly Box[]): Box {
  if (boxes.length === 0) return { min: [0, 0, 0], max: [0, 0, 0] };
  const along = (axis: 0 | 1 | 2) => boxes.flatMap((box) => [box.min[axis], box.max[axis]]);
  const [xs, ys, zs] = [along(0), along(1), along(2)];
  return {
    min: [Math.min(...xs), Math.min(...ys), Math.min(...zs)],
    max: [Math.max(...xs), Math.max(...ys), Math.max(...zs)],
  };
}

export function frameView(mode: CameraMode, boxes: readonly Box[], viewport: Viewport): CameraView {
  const points = boxes.flatMap(corners);
  const all = union(boxes);
  const padX = Math.max(0, MIN_FRAME_MM - (all.max[0] - all.min[0])) / 2;
  const padZ = Math.max(0, MIN_FRAME_MM - (all.max[2] - all.min[2])) / 2;
  const min: Vec3 = [all.min[0] - padX, all.min[1], all.min[2] - padZ];
  const max: Vec3 = [all.max[0] + padX, all.max[1], all.max[2] + padZ];
  const target: [number, number, number] = [(min[0] + max[0]) / 2, (min[1] + max[1]) / 2, (min[2] + max[2]) / 2];
  const { width: usableW, height: usableH } = usable(viewport);
  if (mode === "top") {
    const spanX = Math.max(max[0] - min[0], 1);
    const spanZ = Math.max(max[2] - min[2], 1);
    return { mode: "top", target, zoom: Math.min(usableW / spanX, usableH / spanZ) };
  }
  const { back, right, up } = basis();
  const tanHalf = Math.tan((lens.fov * Math.PI) / 180 / 2);
  const height = Math.max(viewport.height, 1);
  const tanV = tanHalf * (usableH / height);
  const tanH = tanHalf * (usableW / height);
  const far = () => {
    let needed = MIN_DISTANCE_MM;
    for (const point of points) {
      const rel: Vec3 = [point[0] - target[0], point[1] - target[1], point[2] - target[2]];
      const ahead = dot(rel, back);
      needed = Math.max(needed, ahead + Math.abs(dot(rel, right)) / tanH, ahead + Math.abs(dot(rel, up)) / tanV);
    }
    return needed;
  };
  // A build with something tall on one side is in the middle of the picture as it looks, and not by
  // the box around it.
  for (let n = 0; n < 8; n += 1) {
    const distance = far();
    const middle = (axis: Vec3) => {
      const at = points.map((point) => {
        const rel: Vec3 = [point[0] - target[0], point[1] - target[1], point[2] - target[2]];
        return dot(rel, axis) / Math.max(1, distance - dot(rel, back));
      });
      return at.length === 0 ? 0 : ((Math.min(...at) + Math.max(...at)) / 2) * distance;
    };
    const [x, y] = [middle(right), middle(up)];
    for (const k of [0, 1, 2] as const) target[k] += right[k] * x + up[k] * y;
  }
  return { mode: "tilted", target, distance: far() };
}
