// Soft shapes for a hand, worked out from a few round pieces that melt into each other, so a style
// needs no model file.

import { BufferAttribute, BufferGeometry, type Vector3 } from "three";

/** How far a point is from a surface, in mm: less than 0 inside it. */
export type Shape = (x: number, y: number, z: number) => number;

/** Two shapes as one, melted together over about `k` mm. */
export function melt(a: number, b: number, k: number): number {
  const h = Math.max(k - Math.abs(a - b), 0) / k;
  return Math.min(a, b) - (h * h * k) / 4;
}

/** A round bone from `a` to `b`, as thick as `ra` and `rb` at its ends. */
export function bone(a: Vector3, b: Vector3, ra: number, rb: number): Shape {
  const [bx, by, bz] = [b.x - a.x, b.y - a.y, b.z - a.z];
  const l2 = bx * bx + by * by + bz * bz;
  const rr = ra - rb;
  const a2 = l2 - rr * rr;
  const il2 = 1 / l2;
  return (px, py, pz) => {
    const [x, y, z] = [px - a.x, py - a.y, pz - a.z];
    const along = x * bx + y * by + z * bz;
    const past = along - l2;
    const [ox, oy, oz] = [x * l2 - bx * along, y * l2 - by * along, z * l2 - bz * along];
    const x2 = ox * ox + oy * oy + oz * oz;
    const y2 = along * along * l2;
    const z2 = past * past * l2;
    const k = Math.sign(rr) * rr * rr * x2;
    if (Math.sign(past) * a2 * z2 > k) return Math.sqrt(x2 + z2) * il2 - rb;
    if (Math.sign(along) * a2 * y2 < k) return Math.sqrt(x2 + y2) * il2 - ra;
    return (Math.sqrt(x2 * a2 * il2) + along * rr) * il2 - ra;
  };
}

/** A box of half sizes `half` around `at`, rounded by `round`. */
export function slab(at: readonly [number, number, number], half: readonly [number, number, number], round: number): Shape {
  return (x, y, z) => {
    const qx = Math.abs(x - at[0]) - half[0] + round;
    const qy = Math.abs(y - at[1]) - half[1] + round;
    const qz = Math.abs(z - at[2]) - half[2] + round;
    return Math.hypot(Math.max(qx, 0), Math.max(qy, 0), Math.max(qz, 0)) + Math.min(Math.max(qx, qy, qz), 0) - round;
  };
}

/** Cells to a block. A block far from the surface is not looked into. */
const BLOCK = 4;

/** The surface of `shape` inside `from` to `to`, in cells of `cell` mm. */
export function skin(shape: Shape, from: readonly [number, number, number], to: readonly [number, number, number], cell: number): BufferGeometry {
  const [nx, ny, nz] = [0, 1, 2].map((k) => Math.ceil(((to[k] as number) - (from[k] as number)) / cell / BLOCK) * BLOCK + 1) as [number, number, number];
  const [x0, y0, z0] = from;
  const [row, layer] = [nx, nx * ny];
  const far = new Float32Array(layer * nz).fill(1);
  const reach = (BLOCK / 2) * cell * Math.sqrt(3) * 1.1;
  for (let bz = 0; bz < nz; bz += BLOCK)
    for (let by = 0; by < ny; by += BLOCK)
      for (let bx = 0; bx < nx; bx += BLOCK) {
        const middle = shape(x0 + (bx + BLOCK / 2) * cell, y0 + (by + BLOCK / 2) * cell, z0 + (bz + BLOCK / 2) * cell);
        const look = Math.abs(middle) < reach;
        for (let z = bz; z < Math.min(nz, bz + BLOCK); z += 1)
          for (let y = by; y < Math.min(ny, by + BLOCK); y += 1)
            for (let x = bx; x < Math.min(nx, bx + BLOCK); x += 1) far[x + y * row + z * layer] = look ? shape(x0 + x * cell, y0 + y * cell, z0 + z * cell) : middle;
      }
  // One point in each cell the surface crosses, in the middle of where it crosses the cell's edges.
  const points: number[] = [];
  const at = new Int32Array(layer * nz).fill(-1);
  const faces: number[] = [];
  const steps = [1, row, layer] as const;
  for (let z = 0; z < nz - 1; z += 1)
    for (let y = 0; y < ny - 1; y += 1)
      for (let x = 0; x < nx - 1; x += 1) {
        const here = x + y * row + z * layer;
        let [sx, sy, sz, n] = [0, 0, 0, 0];
        for (let axis = 0; axis < 3; axis += 1) {
          const [u, v] = [(axis + 1) % 3, (axis + 2) % 3];
          for (let corner = 0; corner < 4; corner += 1) {
            const [du, dv] = [corner & 1, corner >> 1];
            const a = here + du * (steps[u] as number) + dv * (steps[v] as number);
            const [fa, fb] = [far[a] as number, far[a + (steps[axis] as number)] as number];
            if (fa < 0 === fb < 0) continue;
            const t = fa / (fa - fb);
            const on = [0, 0, 0];
            on[axis] = t;
            on[u] = du;
            on[v] = dv;
            sx += on[0] as number;
            sy += on[1] as number;
            sz += on[2] as number;
            n += 1;
          }
        }
        if (n === 0) continue;
        at[here] = points.length / 3;
        points.push(x0 + (x + sx / n) * cell, y0 + (y + sy / n) * cell, z0 + (z + sz / n) * cell);
        for (let axis = 0; axis < 3; axis += 1) {
          const inside = (far[here] as number) < 0;
          if (inside === (far[here + (steps[axis] as number)] as number) < 0) continue;
          const [u, v] = [steps[(axis + 1) % 3] as number, steps[(axis + 2) % 3] as number];
          const four = [here, here - u, here - u - v, here - v].map((k) => at[k] ?? -1);
          if (four.some((k) => k < 0)) continue;
          const [a, b, c, d] = four as [number, number, number, number];
          if (inside) faces.push(a, b, c, a, c, d);
          else faces.push(a, c, b, a, d, c);
        }
      }
  // Each point goes onto the surface itself, and the surface's own slope is its normal.
  const normals = new Float32Array(points.length);
  const e = cell * 0.5;
  for (let k = 0; k < points.length; k += 3) {
    const [x, y, z] = [points[k] as number, points[k + 1] as number, points[k + 2] as number];
    const gx = shape(x + e, y, z) - shape(x - e, y, z);
    const gy = shape(x, y + e, z) - shape(x, y - e, z);
    const gz = shape(x, y, z + e) - shape(x, y, z - e);
    const long = Math.hypot(gx, gy, gz) || 1;
    const off = Math.max(-cell / 2, Math.min(cell / 2, shape(x, y, z)));
    normals.set([gx / long, gy / long, gz / long], k);
    points[k] = x - (gx / long) * off;
    points[k + 1] = y - (gy / long) * off;
    points[k + 2] = z - (gz / long) * off;
  }
  const made = new BufferGeometry();
  made.setAttribute("position", new BufferAttribute(new Float32Array(points), 3));
  made.setAttribute("normal", new BufferAttribute(normals, 3));
  made.setIndex(faces);
  return made;
}
