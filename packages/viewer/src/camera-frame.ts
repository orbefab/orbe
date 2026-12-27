// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
// Where the cameras sit to frame a box, in the viewer's world: mm, +Y up.

import type { Vec3 } from "./protocol";

/** An axis-aligned box in the viewer's world. */
export interface Box {
  readonly min: Vec3;
  readonly max: Vec3;
}

export const CAMERA_FOV_DEG = 22;
export const MIN_DISTANCE_MM = 28;
// Off straight down, from the front left. A connector's opening faces -X in the part frame,
// so the camera sits in front of that opening, and lower than an overhead view.
const CAMERA_TILT_DEG = 47;
const CAMERA_AZIMUTH_DEG = -35;
const CAMERA_DISTANCE_MM = 110;
const FRAME_INSET_PX = 56;
// On a phone the inset would leave a board too small to press, so a picture up to this wide keeps
// a twentieth of its width clear on each side.
const PHONE_PX = 480;
const PHONE_SPAN = 0.9;

const radians = (degrees: number) => (degrees * Math.PI) / 180;

export interface Viewport {
  readonly width: number;
  readonly height: number;
}

/** What the camera looks at and how far it stands. */
export interface CameraView {
  readonly target: Vec3;
  readonly distance: number;
}

/** The way the camera looks: from straight up and about it, in radians, and its lens in degrees. */
export interface From {
  readonly polar: number;
  readonly azimuth: number;
  readonly fov: number;
}

/** The view a scene opens with. */
export const OPENING: From = { polar: radians(CAMERA_TILT_DEG), azimuth: radians(CAMERA_AZIMUTH_DEG), fov: CAMERA_FOV_DEG };

interface Basis {
  readonly back: Vec3;
  readonly right: Vec3;
  readonly up: Vec3;
}

function basis({ polar, azimuth }: From): Basis {
  const back: Vec3 = [Math.sin(polar) * Math.sin(azimuth), Math.cos(polar), Math.sin(polar) * Math.cos(azimuth)];
  const right: Vec3 = [Math.cos(azimuth), 0, -Math.sin(azimuth)];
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

/** The eight corners of a box. */
export function corners(box: Box): Vec3[] {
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

export const openingOffset = (): Vec3 => cameraPosition({ target: [0, 0, 0], distance: CAMERA_DISTANCE_MM });

/** The width and height of the picture the scene may fill. The site's `placed` says the same in CSS. */
export function usable({ width, height }: Viewport): Viewport {
  return {
    width: Math.max(width - 2 * FRAME_INSET_PX, Math.min(width, PHONE_PX) * PHONE_SPAN),
    height: Math.max(height - 2 * FRAME_INSET_PX, height / 2),
  };
}

export function cameraPosition({ target, distance }: CameraView, from = OPENING): Vec3 {
  const { back } = basis(from);
  return [target[0] + back[0] * distance, target[1] + back[1] * distance, target[2] + back[2] * distance];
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

/** Where the camera stands to show every box, looking `from` its way. */
export function frameView(boxes: readonly Box[], viewport: Viewport, from = OPENING): CameraView {
  const points = boxes.flatMap(corners);
  const { min, max } = union(boxes);
  const target: Vec3 = [(min[0] + max[0]) / 2, (min[1] + max[1]) / 2, (min[2] + max[2]) / 2];
  const { width: usableW, height: usableH } = usable(viewport);
  const { back, right, up } = basis(from);
  const tanHalf = Math.tan(radians(from.fov) / 2);
  const height = Math.max(viewport.height, 1);
  const tanV = tanHalf * (usableH / height);
  const tanH = tanHalf * (usableW / height);
  // A small scene looks as small through any lens.
  let needed = (MIN_DISTANCE_MM * Math.tan(radians(CAMERA_FOV_DEG) / 2)) / tanHalf;
  for (const point of points) {
    const rel: Vec3 = [point[0] - target[0], point[1] - target[1], point[2] - target[2]];
    const ahead = dot(rel, back);
    needed = Math.max(needed, ahead + Math.abs(dot(rel, right)) / tanH, ahead + Math.abs(dot(rel, up)) / tanV);
  }
  return { target, distance: needed };
}
