// What a hand holds in front of a sensor, in wood: a jointed hand, a block and a cup. Each is made
// around the point the sensor sees: its face lies at the origin, and it stands back along +Y.

import { CanvasTexture, CapsuleGeometry, Group, LatheGeometry, Mesh, MeshStandardMaterial, RepeatWrapping, SphereGeometry, SRGBColorSpace, Vector2, Vector3 } from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";

export const PROPS = ["hand", "block", "cup"] as const;
export type Prop = (typeof PROPS)[number];

/** Half of what each takes up across the line, and how far it stands back, in mm. */
export const SPAN: Readonly<Record<Prop, readonly [across: number, tall: number, back: number]>> = { hand: [19, 36, 9], block: [24, 24, 18], cup: [17, 20, 34] };

/** Fine streaks along the wood. */
function woodGrain(ground: string): CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = 128;
  canvas.height = 64;
  const pen = canvas.getContext("2d") as CanvasRenderingContext2D;
  pen.fillStyle = ground;
  pen.fillRect(0, 0, 128, 64);
  let seed = 11;
  const next = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  for (let k = 0; k < 46; k += 1) {
    pen.strokeStyle = `rgba(${next() > 0.5 ? "120,72,30" : "255,226,176"},${0.06 + next() * 0.16})`;
    pen.lineWidth = 0.4 + next() * 1.6;
    const y = next() * 64;
    pen.beginPath();
    pen.moveTo(0, y);
    pen.bezierCurveTo(40, y + next() * 6 - 3, 84, y + next() * 6 - 3, 128, y);
    pen.stroke();
  }
  const texture = new CanvasTexture(canvas);
  texture.colorSpace = SRGBColorSpace;
  texture.wrapS = RepeatWrapping;
  texture.wrapT = RepeatWrapping;
  return texture;
}

let made: { readonly pale: MeshStandardMaterial; readonly dark: MeshStandardMaterial } | undefined;
export const wood = () => (made ??= { pale: new MeshStandardMaterial({ map: woodGrain("#e0b67c"), roughness: 0.6 }), dark: new MeshStandardMaterial({ map: woodGrain("#b98250"), roughness: 0.6 }) });

/** A capsule from `a` to `b`. */
function bone(a: Vector3, b: Vector3, radius: number): Mesh {
  const mesh = new Mesh(new CapsuleGeometry(radius, a.distanceTo(b), 6, 14), wood().pale);
  mesh.position.lerpVectors(a, b, 0.5);
  mesh.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), b.clone().sub(a).normalize());
  return mesh;
}

/** A hand such as people draw from: pale pieces on darker joints. The palm lies on the origin and
 * faces -Y, and the fingers point to -Z, a little bent. */
function hand(): Group {
  const whole = new Group();
  const joint = (at: Vector3, radius: number) => {
    const ball = new Mesh(new SphereGeometry(radius, 14, 10), wood().dark);
    ball.position.copy(at);
    whole.add(ball);
  };
  const palm = new Mesh(new RoundedBoxGeometry(27, 7.4, 27, 5, 3.4), wood().pale);
  palm.position.set(0, 4.2, 4);
  whole.add(palm);
  const wrist = new Vector3(0, 4.4, 19.5);
  joint(wrist, 5);
  const arm = new Mesh(new RoundedBoxGeometry(17, 9, 15, 5, 4.2), wood().pale);
  arm.position.set(0, 4.6, 28);
  whole.add(arm);
  const finger = (from: Vector3, side: number, down: number, lengths: readonly number[], radius: number) => {
    let at = from.clone();
    let bend = 0.05;
    joint(at, radius * 0.94);
    for (const length of lengths) {
      const way = new Vector3(Math.sin(side) * Math.cos(bend), -Math.sin(bend), -Math.cos(side) * Math.cos(bend));
      whole.add(bone(at.clone().addScaledVector(way, radius * 0.95), at.clone().addScaledVector(way, length - radius * 0.95), radius));
      at = at.clone().addScaledVector(way, length);
      if (length !== lengths.at(-1)) joint(at, radius * 0.94);
      bend += down;
    }
  };
  for (const [x, side, reach] of [
    [-10.2, -0.1, 0.92],
    [-3.5, -0.02, 1.04],
    [3.3, 0.05, 0.98],
    [9.9, 0.15, 0.78],
  ] as const) {
    finger(new Vector3(x, 4.2, -10.5), side, 0.13, [11.5 * reach, 9 * reach, 7.6 * reach], 3);
  }
  finger(new Vector3(-13, 3.8, 8), -0.85, 0.1, [11.5, 9.5], 3.3);
  return whole;
}

function block(): Group {
  const whole = new Group();
  const [x, z, y] = SPAN.block;
  const mesh = new Mesh(new RoundedBoxGeometry(2 * x, y, 2 * z, 3, 1.4), wood().pale);
  mesh.position.y = y / 2;
  whole.add(mesh);
  return whole;
}

/** A turned cup, seen by its bottom. */
function cup(): Group {
  const whole = new Group();
  const outline = [[0, 0], [11.5, 0], [12.6, 1], [15.6, 32], [16, 34], [14.8, 34], [14.2, 32], [11.4, 3], [0, 3]].map(([x, y]) => new Vector2(x, y));
  whole.add(new Mesh(new LatheGeometry(outline, 48), wood().pale));
  const ring = new Mesh(new LatheGeometry([[14.4, 22], [15, 22.2], [15.3, 25.8], [14.7, 26]].map(([x, y]) => new Vector2(x, y)), 48), wood().dark);
  whole.add(ring);
  return whole;
}

const MAKE: Readonly<Record<Prop, () => Group>> = { hand, block, cup };

export function propOf(kind: Prop): Group {
  const whole = MAKE[kind]();
  whole.traverse((each) => {
    if (!(each instanceof Mesh)) return;
    each.castShadow = true;
    each.receiveShadow = true;
    each.userData.lookSmooth = true;
  });
  return whole;
}
