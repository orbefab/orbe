// A person's hand in a sleeve, in the skin tone asked for.

import { BufferAttribute, BufferGeometry, Color, Group, Mesh, MeshStandardMaterial, Vector3 } from "three";
import { finished } from "./dress";
import { FINGERS } from "./hand-pose";
import { bone, melt, type Shape, skin, slab } from "./hand-shape";

const v = (x: number, y: number, z: number) => new Vector3(x, y, z);
const FULL = [1, 0.93, 1.0, 0.86, 0.9, 0.76] as const;
const THUMB = [1.12, 0.92, 0.98, 0.78] as const;

interface Joint {
  readonly at: Vector3;
  readonly way: Vector3;
  readonly radius: number;
}
const joints: Joint[] = [];
const tips: Joint[] = [];

/** A finger: thick at its joints and thin between them. */
function fingerOf(k: number): Shape {
  const { at, radius } = FINGERS[k] as (typeof FINGERS)[number];
  const thumb = k === 4;
  const wide = radius * (thumb ? 0.98 : ([0.94, 0.97, 0.93, 0.83][k] as number));
  const share = thumb ? THUMB : FULL;
  const bones: Shape[] = [];
  let last = share[0] * wide;
  for (let n = 0; n + 1 < at.length; n += 1) {
    const [from, to] = [at[n] as Vector3, (at[n + 1] as Vector3).clone()];
    const way = to.clone().sub(from).normalize();
    const [thin, end] = [(share[2 * n + 1] as number) * wide, (share[Math.min(2 * n + 2, share.length - 1)] as number) * wide];
    const final = n + 2 === at.length;
    if (final) {
      const tip = (share.at(-1) as number) * wide;
      to.addScaledVector(way, -tip);
      bones.push(bone(from, to, last, tip));
      tips.push({ at: to, way, radius: tip });
    } else {
      const middle = from.clone().lerp(to, 0.5);
      bones.push(bone(from, middle, last, thin), bone(middle, to, thin, end));
      joints.push({ at: to, way: way.clone().add((at[n + 2] as Vector3).clone().sub(to).normalize()).normalize(), radius: end });
    }
    last = end;
  }
  return (x, y, z) => {
    let d = 1e3;
    for (const each of bones) d = melt(d, each(x, y, z), 0.7);
    return d;
  };
}

function handOf(): Shape {
  joints.length = 0;
  tips.length = 0;
  const fingers = FINGERS.map((_, k) => fingerOf(k));
  // The bones of the back of the hand run from the wrist to each knuckle.
  const back = FINGERS.slice(0, 4).map(({ at }, k) => {
    const { x, z } = at[0] as Vector3;
    return bone(v(x * 0.5, 4.5, 15), v(x * 0.96, 4.35, z + 1.6), 3.3, k === 3 ? 2.95 : 3.3);
  });
  const knuckles = FINGERS.slice(0, 4).map(({ at }) => bone(v((at[0] as Vector3).x * 0.96, 5.3, -8.7), v((at[0] as Vector3).x * 0.93, 4.9, -5), 2.35, 1.6));
  const heel = [bone(v(-6, 3.6, 13), v(-11.4, 3.6, 5.5), 3.2, 3.3), bone(v(7, 3.7, 13.5), v(9.6, 3.7, -4), 3.3, 3.1), slab([0, 3.9, 3], [9, 3.1, 11], 2.4)];
  const wrist = [bone(v(-3.7, 4.6, 15), v(-3.9, 4.6, 32), 3.5, 3.9), bone(v(3.7, 4.6, 15), v(3.9, 4.6, 32), 3.5, 3.9)];
  const palm: Shape = (x, y, z) => {
    let d = 1e3;
    for (const each of back) d = melt(d, each(x, y, z), 1.6);
    for (const each of heel) d = melt(d, each(x, y, z), 3.4);
    for (const each of wrist) d = melt(d, each(x, y, z), 4);
    for (const each of knuckles) d = melt(d, each(x, y, z), 1.8);
    return d;
  };
  // The web of the thumb.
  const web = bone(v(-13.5, 3.7, 4.5), v(-10, 4.0, -2), 1.8, 1.8);
  return (x, y, z) => {
    const hand = palm(x, y, z);
    let d = hand;
    for (const [k, each] of fingers.entries()) {
      const own = each(x, y, z);
      if (own > 9) continue;
      d = melt(d, melt(own, k === 4 ? melt(hand, web(x, y, z), 4) : hand, k === 4 ? 4 : 2.6), 0.5);
    }
    for (const { at, way, radius } of joints) {
      const [px, py, pz] = [x - at.x, y - at.y, z - at.z];
      if (Math.abs(px) > 5 || Math.abs(pz) > 5 || py < 0) continue;
      const along = px * way.x + py * way.y + pz * way.z;
      const off = Math.hypot(px - along * way.x, pz - along * way.z);
      const over = Math.max(0, 1 - (off / radius) ** 2) * Math.min(1, py / radius);
      const line = (to: number, wide: number) => Math.exp(-(((along - to) / wide) ** 2));
      d += over * (0.17 * line(0, 0.3) + 0.11 * line(-0.95, 0.28) + 0.11 * line(0.95, 0.28)) - 0.16 * over * line(0, 1.7);
    }
    return d;
  };
}

/** A nail set into the end of a finger: a curved plate with a round front. */
function nails(): BufferGeometry {
  const points: number[] = [];
  const normals: number[] = [];
  const white: number[] = [];
  const faces: number[] = [];
  const n = 12;
  for (const { at, way, radius } of tips) {
    const side = new Vector3(0, 1, 0).cross(way).normalize();
    const up = way.clone().cross(side).normalize();
    const start = points.length / 3;
    for (let a = 0; a <= n; a += 1) {
      for (let b = 0; b <= n; b += 1) {
        const [s, t] = [(2 * a) / n - 1, (2 * b) / n - 1];
        // A square made round at its corners.
        const [u, w] = [s * Math.sqrt(1 - 0.42 * t * t), t * Math.sqrt(1 - 0.42 * s * s)];
        const turn = u * 0.98;
        const edge = Math.max(Math.abs(s), Math.abs(t));
        const lift = radius * (0.985 + 0.05 * (1 - edge ** 6));
        const along = radius * (0.05 + 0.92 * w);
        const drop = Math.max(0, along / radius - 0.35) ** 2 * 0.3 * radius;
        const out = side.clone().multiplyScalar(Math.sin(turn)).addScaledVector(up, Math.cos(turn));
        const point = at.clone().addScaledVector(out, lift).addScaledVector(way, along).addScaledVector(up, -drop);
        points.push(...point.toArray());
        normals.push(...out.addScaledVector(way, 0.22 * w).normalize().toArray());
        white.push(w > 0.8 ? 1 : 0);
        if (a < n && b < n) {
          const k = start + a * (n + 1) + b;
          faces.push(k, k + 1, k + n + 1, k + 1, k + n + 2, k + n + 1);
        }
      }
    }
  }
  const made = new BufferGeometry();
  made.setAttribute("position", new BufferAttribute(new Float32Array(points), 3));
  made.setAttribute("normal", new BufferAttribute(new Float32Array(normals), 3));
  made.setAttribute("white", new BufferAttribute(new Float32Array(white), 1));
  made.setIndex(faces);
  return made;
}

/** Colours each point of the hand: redder where the bones lie close under the skin, lighter on the
 * palm, which hardly differs from one tone to another. */
function tint(shape: BufferGeometry, tone: Color): void {
  const at = shape.getAttribute("position");
  const slope = shape.getAttribute("normal");
  const red = tone.clone().multiply(new Color(1.0, 0.68, 0.6));
  const deep = tone.clone().multiply(new Color(0.72, 0.5, 0.44));
  const pale = tone.clone().lerp(new Color("#eebfa4"), 0.42);
  const colours = new Float32Array(at.count * 3);
  const colour = new Color();
  const p = new Vector3();
  const near = (to: Vector3, size: number) => Math.exp(-p.distanceToSquared(to) / (size * size));
  const over = joints.map(({ at: j, radius }) => j.clone().add(v(0, radius, 0)));
  const knuckles = FINGERS.slice(0, 4).map(({ at: [first] }) => v((first as Vector3).x * 0.96, 7.4, -8.4));
  for (let k = 0; k < at.count; k += 1) {
    p.fromBufferAttribute(at, k);
    const up = slope.getY(k);
    let flush = 0;
    for (const each of over) flush += 0.62 * near(each, 2.3);
    for (const each of knuckles) flush += 0.42 * near(each, 3);
    for (const { at: tip, radius } of tips) flush += 0.55 * near(tip, radius * 1.5);
    colour.copy(tone).lerp(pale, Math.min(1, Math.max(0, 0.25 - up)));
    colour.lerp(red, Math.min(0.85, flush));
    let fold = 0;
    for (const { at: j, way, radius } of joints) {
      const along = (p.x - j.x) * way.x + (p.y - j.y) * way.y + (p.z - j.z) * way.z;
      if (up > 0.3 && Math.hypot(p.x - j.x, p.z - j.z) < radius * 1.2) fold += Math.exp(-((along / 0.32) ** 2)) * up;
    }
    colour.lerp(deep, Math.min(0.5, 0.45 * fold));
    colours.set([colour.r, colour.g, colour.b], 3 * k);
  }
  shape.setAttribute("color", new BufferAttribute(colours, 3));
}

let shapes: { readonly hand: BufferGeometry; readonly nails: BufferGeometry; readonly sleeve: BufferGeometry; readonly cuff: BufferGeometry } | undefined;

/** The sleeve: soft cloth that ends in a turned-up cuff, so the arm has a way to stop. */
function sleeves(): { sleeve: BufferGeometry; cuff: BufferGeometry } {
  const tube = (from: number, to: number, x: number, y: number): Shape => slab([0, 4.6, (from + to) / 2], [x, y, (to - from) / 2], Math.min(x, y, (to - from) / 2) * 0.98);
  const body = tube(23, 36.5, 9.1, 6.2);
  const turned = tube(20.4, 26.6, 9.9, 6.7);
  const inside = slab([0, 4.6, 19], [8.1, 4.9, 3.4], 3.3);
  return {
    sleeve: skin((x, y, z) => body(x, y, z) + 0.13 * Math.sin(z * 1.5 + 0.35 * x) * Math.min(1, Math.max(0, (z - 26) / 3)), [-12, -4, 21], [12, 13, 39], 0.6),
    cuff: skin((x, y, z) => -melt(-turned(x, y, z), inside(x, y, z), 0.6), [-12, -4, 18], [12, 13, 28], 0.6),
  };
}

export function skinHand(tone: string): Group {
  shapes ??= { hand: skin(handOf(), [-33, -6, -43], [18, 11, 25], 0.5), nails: nails(), ...sleeves() };
  const hand = shapes.hand.clone();
  const own = new Color(tone);
  tint(hand, own);
  const nail = shapes.nails.clone();
  const white = nail.getAttribute("white");
  const plate = own.clone().lerp(new Color("#f3c3b4"), 0.45);
  const rim = own.clone().lerp(new Color("#f6e8de"), 0.75);
  const colours = new Float32Array(white.count * 3);
  for (let k = 0; k < white.count; k += 1) (white.getX(k) > 0 ? rim : plate).toArray(colours, 3 * k);
  nail.setAttribute("color", new BufferAttribute(colours, 3));

  const whole = new Group();
  whole.add(new Mesh(hand, finished(new MeshStandardMaterial({ vertexColors: true, roughness: 0.58 }), { rough: 0.58, room: 0.9 })));
  whole.add(new Mesh(nail, finished(new MeshStandardMaterial({ vertexColors: true, roughness: 0.32 }), { rough: 0.32 })));
  const cloth = finished(new MeshStandardMaterial({ color: "#5d7896", roughness: 0.92 }), { rough: 0.92 });
  const turned = finished(new MeshStandardMaterial({ color: "#87a0b9", roughness: 0.92 }), { rough: 0.92 });
  whole.add(new Mesh(shapes.sleeve, cloth), new Mesh(shapes.cuff, turned));
  return whole;
}
