// A work glove: leather on the palm, the fingertips and over the knuckles, and canvas on the back
// with a wide cuff.

import { BufferAttribute, type BufferGeometry, CanvasTexture, CapsuleGeometry, Group, InstancedMesh, Matrix4, Mesh, MeshStandardMaterial, Quaternion, RepeatWrapping, SRGBColorSpace, Vector3 } from "three";
import { finished } from "./dress";
import { FINGERS } from "./hand-pose";
import { bone, melt, type Shape, skin, slab } from "./hand-shape";

const v = (x: number, y: number, z: number) => new Vector3(x, y, z);

function glove(): Shape {
  const fingers = FINGERS.map(({ at, radius }, k) => {
    const wide = radius * (k === 4 ? 1.06 : k === 3 ? 0.98 : 1.06);
    const bones = at.slice(1).map((to, n) => {
      const from = at[n] as Vector3;
      const end = n + 2 === at.length ? to.clone().addScaledVector(to.clone().sub(from).normalize(), -wide) : to;
      return bone(from, end, wide * 1.02, n + 2 === at.length ? wide * 0.94 : wide * 0.98);
    });
    return (x: number, y: number, z: number) => bones.reduce((d, each) => melt(d, each(x, y, z), 1), 1e3);
  });
  const body = slab([0, 4.35, 4.5], [13.3, 4.1, 14], 3.9);
  const ball = bone(v(-5, 4, 13), v(-12, 4, 6), 3.7, 3.7);
  const wrist = slab([0, 4.6, 19], [9, 4.4, 8], 4.2);
  const palm: Shape = (x, y, z) => melt(melt(body(x, y, z), ball(x, y, z), 3), wrist(x, y, z), 5);
  return (x, y, z) => {
    const hand = palm(x, y, z);
    let d = hand;
    for (const [k, each] of fingers.entries()) {
      const own = each(x, y, z);
      if (own < 9) d = melt(d, melt(own, hand, k === 4 ? 4 : 2.2), 0.4);
    }
    return d;
  };
}

/** Lays a flat pattern over `shape` from above, `mm` to a tile. */
function lay(shape: BufferGeometry, mm: number): BufferGeometry {
  const at = shape.getAttribute("position");
  const on = new Float32Array(at.count * 2);
  for (let k = 0; k < at.count; k += 1) on.set([(at.getX(k) + at.getY(k) * 0.6) / mm, (at.getZ(k) + at.getY(k) * 0.35) / mm], 2 * k);
  shape.setAttribute("uv", new BufferAttribute(on, 2));
  return shape;
}

function pattern(px: number, draw: (pen: CanvasRenderingContext2D, next: () => number) => void): CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = px;
  canvas.height = px;
  let seed = 23;
  draw(canvas.getContext("2d") as CanvasRenderingContext2D, () => (seed = (seed * 16807) % 2147483647) / 2147483647);
  const texture = new CanvasTexture(canvas);
  texture.colorSpace = SRGBColorSpace;
  texture.wrapS = RepeatWrapping;
  texture.wrapT = RepeatWrapping;
  texture.anisotropy = 4;
  return texture;
}

/** Canvas: threads over and under each other. */
const weave = () =>
  pattern(64, (pen) => {
    pen.fillStyle = "#4f6272";
    pen.fillRect(0, 0, 64, 64);
    for (let y = 0; y < 8; y += 1)
      for (let x = 0; x < 8; x += 1) {
        pen.fillStyle = (x + y) % 2 === 0 ? "#6d8192" : "#5b6f80";
        if ((x + y) % 2 === 0) pen.fillRect(x * 8, y * 8 + 1, 8, 6);
        else pen.fillRect(x * 8 + 1, y * 8, 6, 8);
      }
  });

/** Leather: a fine grain of light and dark. */
const hide = () =>
  pattern(128, (pen, next) => {
    pen.fillStyle = "#cf9f5b";
    pen.fillRect(0, 0, 128, 128);
    for (let k = 0; k < 900; k += 1) {
      pen.fillStyle = next() > 0.5 ? `rgba(255,228,170,${0.05 + next() * 0.1})` : `rgba(96,58,20,${0.04 + next() * 0.1})`;
      pen.beginPath();
      pen.ellipse(next() * 128, next() * 128, 1 + next() * 4, 1 + next() * 3, next() * 3, 0, 7);
      pen.fill();
    }
  });

export function gloveHand(): Group {
  const canvas = finished(new MeshStandardMaterial({ map: weave(), roughness: 0.95 }), { rough: 0.95 });
  const leather = finished(new MeshStandardMaterial({ map: hide(), roughness: 0.72 }), { rough: 0.72 });
  const thread = finished(new MeshStandardMaterial({ color: "#f2e6cb", roughness: 0.9 }), { rough: 0.9 });
  const whole = new Group();
  const hand = glove();
  const [from, to] = [[-34, -6, -44], [19, 13, 24]] as const;
  whole.add(new Mesh(lay(skin(hand, from, to, 0.7), 5), canvas));

  // The leather lies a little proud of the canvas, wherever one of its pieces is.
  const joints = FINGERS.map(({ at }) => ({ from: at.at(-2) as Vector3, way: (at.at(-1) as Vector3).clone().sub(at.at(-2) as Vector3).normalize() }));
  const strap = slab([0, 8, -5.6], [40, 6, 3.4], 1.4);
  const pieces: Shape = (x, y, z) => {
    let d = Math.min(y - 2.6, strap(x, y, z));
    for (const { from: j, way } of joints) d = Math.min(d, Math.max(0.6 - ((x - j.x) * way.x + (y - j.y) * way.y + (z - j.z) * way.z), Math.hypot(x - j.x, y - j.y, z - j.z) - 13));
    return d;
  };
  whole.add(new Mesh(lay(skin((x, y, z) => -melt(-(hand(x, y, z) - 0.38), -pieces(x, y, z), 0.5), from, to, 0.5), 26), leather));

  // The cuff: stiff, wider toward its end, and open.
  const tube = (x: number, y: number, z: number, wide: number, tall: number) => {
    const s = 1 + (z - 19) * 0.02;
    return (Math.hypot(x / (wide * s), (y - 4.7) / (tall * s)) - 1) * tall * s;
  };
  const cuff: Shape = (x, y, z) => {
    const solid = -melt(-tube(x, y, z, 10.4, 5.9), 8 - Math.abs(z - 27.6), 0.8);
    return -melt(-solid, Math.max(tube(x, y, z, 9.5, 5), 23 - z), 0.6);
  };
  whole.add(new Mesh(lay(skin(cuff, [-15, -5, 18], [15, 15, 38], 0.6), 26), leather));

  // Stitches along the strap and around the cuff, laid on from above.
  const drop = (shape: Shape, x: number, z: number) => {
    let y = 14;
    for (let k = 0; k < 40 && y > 2; k += 1) y -= Math.max(0.02, shape(x, y, z) * 0.8);
    return y;
  };
  const places: { readonly at: Vector3; readonly way: Vector3 }[] = [];
  const seam = (shape: Shape, z: number, half: number, off: number) => {
    for (let x = -half; x <= half; x += 1.35) {
      const [a, b] = [v(x - 0.3, drop(shape, x - 0.3, z), z), v(x + 0.3, drop(shape, x + 0.3, z), z)];
      if (a.y < 4 || Math.abs(a.y - b.y) > 0.5) continue;
      places.push({ at: a.clone().lerp(b, 0.5).add(v(0, off, 0)), way: b.sub(a).normalize() });
    }
  };
  seam(hand, -8, 13.4, 0.42);
  seam(hand, -3.2, 13.4, 0.42);
  seam(cuff, 21.4, 9.4, 0.04);
  seam(cuff, 33.6, 11, 0.04);
  const stitches = new InstancedMesh(new CapsuleGeometry(0.17, 0.6, 3, 6), thread, places.length);
  const put = new Matrix4();
  for (const [k, { at, way }] of places.entries()) stitches.setMatrixAt(k, put.compose(at, new Quaternion().setFromUnitVectors(v(0, 1, 0), way), v(1, 1, 1)));
  whole.add(stitches);
  return whole;
}
