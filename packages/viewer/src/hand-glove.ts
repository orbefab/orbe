// A work glove: leather on the palm, the fingertips and over the knuckles, and canvas on the back
// with a wide cuff.

import { BufferAttribute, BufferGeometry, CanvasTexture, CapsuleGeometry, Group, Mesh, MeshStandardMaterial, Quaternion, RepeatWrapping, SRGBColorSpace, Vector3 } from "three";
import { finished } from "./dress";
import { FINGERS } from "./hand-pose";
import { bone, boxed, grown, melt, type Shape, skin, slab } from "./hand-shape";

const v = (x: number, y: number, z: number) => new Vector3(x, y, z);

function glove(): Shape {
  const fingers = FINGERS.map(({ at, radius }, k) => {
    const wide = radius * (k === 4 ? 1.06 : k === 3 ? 0.98 : 1.06);
    const bones = at.slice(1).map((to, n) => {
      const from = at[n] as Vector3;
      const end = n + 2 === at.length ? to.clone().addScaledVector(to.clone().sub(from).normalize(), -wide) : to;
      return bone(from, end, wide * 1.02, n + 2 === at.length ? wide * 0.94 : wide * 0.98);
    });
    return (x: number, y: number, z: number) => {
      let d = 1e3;
      for (const each of bones) d = melt(d, each(x, y, z), 1);
      return d;
    };
  });
  const body = slab([0, 4.45, 4.5], [13.3, 3.7, 14], 3.6);
  const ball = bone(v(-5, 4, 13), v(-12, 4, 6), 3.7, 3.7);
  const wrist = slab([0, 4.6, 19], [9, 4.4, 8], 4.2);
  const palm: Shape = (x, y, z) => melt(melt(body(x, y, z), ball(x, y, z), 3), wrist(x, y, z), 5);
  return grown(boxed(palm, [-16, 0, -10], [14, 9.5, 28], 4.5), FINGERS.map(({ at, radius }, k) => ({ shape: fingers[k] as Shape, k: k === 4 ? 4 : 2.2, from: at[0] as Vector3, to: at.at(-1) as Vector3, radius: radius * 1.35 })), 0.4);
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
      pen.fillStyle = next() > 0.5 ? `rgba(255,228,170,${0.03 + next() * 0.06})` : `rgba(96,58,20,${0.03 + next() * 0.05})`;
      pen.beginPath();
      pen.ellipse(next() * 128, next() * 128, 1 + next() * 4, 1 + next() * 3, next() * 3, 0, 7);
      pen.fill();
    }
  });

/** A short piece of thread at each place, all in one shape. */
function dashes(places: readonly { readonly at: Vector3; readonly way: Vector3 }[]): BufferGeometry {
  const one = new CapsuleGeometry(0.24, 0.55, 3, 6);
  const index = one.index as BufferAttribute;
  const [at, slope] = [one.getAttribute("position"), one.getAttribute("normal")];
  const [points, normals, faces]: [number[], number[], number[]] = [[], [], []];
  const turn = new Quaternion();
  const p = v(0, 0, 0);
  for (const [n, place] of places.entries()) {
    turn.setFromUnitVectors(v(0, 1, 0), place.way);
    for (let k = 0; k < at.count; k += 1) {
      points.push(...p.fromBufferAttribute(at, k).applyQuaternion(turn).add(place.at).toArray());
      normals.push(...p.fromBufferAttribute(slope, k).applyQuaternion(turn).toArray());
    }
    for (let k = 0; k < index.count; k += 1) faces.push(index.getX(k) + n * at.count);
  }
  const all = new BufferGeometry();
  all.setAttribute("position", new BufferAttribute(new Float32Array(points), 3));
  all.setAttribute("normal", new BufferAttribute(new Float32Array(normals), 3));
  return all.setIndex(faces);
}

export async function gloveHand(): Promise<Group> {
  const canvas = finished(new MeshStandardMaterial({ map: weave(), roughness: 0.95 }), { rough: 0.95 });
  const leather = finished(new MeshStandardMaterial({ map: hide(), roughness: 0.72 }), { rough: 0.72 });
  const thread = finished(new MeshStandardMaterial({ color: "#f2e6cb", roughness: 0.9 }), { rough: 0.9 });
  const whole = new Group();
  const hand = glove();
  const [from, to] = [[-34, -6, -44], [19, 13, 24]] as const;
  whole.add(new Mesh(lay(await skin(hand, from, to, 0.8), 5), canvas));

  // The leather lies a little proud of the canvas, wherever one of its pieces is.
  const joints = FINGERS.map(({ at }) => ({ from: at.at(-2) as Vector3, way: (at.at(-1) as Vector3).clone().sub(at.at(-2) as Vector3).normalize() }));
  const strap = slab([0, 8, -5.6], [40, 6, 3.4], 1.4);
  const pieces: Shape = (x, y, z) => {
    let d = Math.min(y - 2.6, strap(x, y, z));
    for (const { from: j, way } of joints) {
      const [px, py, pz] = [x - j.x, y - j.y, z - j.z];
      d = Math.min(d, Math.max(0.6 - (px * way.x + py * way.y + pz * way.z), Math.sqrt(px * px + py * py + pz * pz) - 13));
    }
    return d;
  };
  const cover: Shape = (x, y, z) => -melt(-(hand(x, y, z) - 0.38), -pieces(x, y, z), 0.5);
  whole.add(new Mesh(lay(await skin(cover, from, to, 0.65), 26), leather));

  // The cuff: stiff, wider toward its end, and open.
  const tube = (x: number, y: number, z: number, wide: number, tall: number) => {
    const s = 1 + (z - 19) * 0.012;
    return (Math.hypot(x / (wide * s), (y - 4.7) / (tall * s)) - 1) * tall * s;
  };
  const cuff: Shape = (x, y, z) => {
    const solid = -melt(-tube(x, y, z, 10.2, 5.6), 8 - Math.abs(z - 27.6), 0.8);
    return -melt(-solid, Math.max(tube(x, y, z, 9.3, 4.7), 23 - z), 0.6);
  };
  whole.add(new Mesh(lay(await skin(cuff, [-15, -5, 18], [15, 15, 38], 0.6), 26), leather));

  // Stitches along the strap and around the cuff, laid on from above.
  const drop = (shape: Shape, x: number, z: number) => {
    let y = 14;
    for (let k = 0; k < 60 && y > 2; k += 1) {
      const over = shape(x, y, z);
      if (over < 0.02) break;
      y -= over * 0.8;
    }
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
  seam(cover, -8, 13.4, 0.1);
  seam(cover, -3.2, 13.4, 0.1);
  seam(cuff, 21.4, 9.4, 0.1);
  seam(cuff, 33.6, 10.4, 0.1);
  whole.add(new Mesh(dashes(places), thread));
  return whole;
}
