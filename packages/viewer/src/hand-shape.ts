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
  const { x: ax, y: ay, z: az } = a;
  const bx = b.x - ax;
  const by = b.y - ay;
  const bz = b.z - az;
  const l2 = bx * bx + by * by + bz * bz;
  const rr = ra - rb;
  const a2 = l2 - rr * rr;
  const il2 = 1 / l2;
  const side = Math.sign(rr) * rr * rr;
  return (px, py, pz) => {
    const x = px - ax;
    const y = py - ay;
    const z = pz - az;
    const along = x * bx + y * by + z * bz;
    const past = along - l2;
    const ox = x * l2 - bx * along;
    const oy = y * l2 - by * along;
    const oz = z * l2 - bz * along;
    const x2 = ox * ox + oy * oy + oz * oz;
    const y2 = along * along * l2;
    const z2 = past * past * l2;
    const k = side * x2;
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
    const ox = Math.max(qx, 0);
    const oy = Math.max(qy, 0);
    const oz = Math.max(qz, 0);
    return Math.sqrt(ox * ox + oy * oy + oz * oz) + Math.min(Math.max(qx, qy, qz), 0) - round;
  };
}

/** `shape`, worked out only within `near` mm of the box around it. Farther off, how far the box is
 * will do. */
export function boxed(shape: Shape, from: readonly [number, number, number], to: readonly [number, number, number], near: number): Shape {
  const around = slab([(from[0] + to[0]) / 2, (from[1] + to[1]) / 2, (from[2] + to[2]) / 2], [(to[0] - from[0]) / 2, (to[1] - from[1]) / 2, (to[2] - from[2]) / 2], 0);
  return (x, y, z) => {
    const d = around(x, y, z);
    return d > near ? d : shape(x, y, z);
  };
}

/** Fingers that grow out of `palm`: each melts into it over its own `k` mm, and two of them meet in a
 * fold `fold` mm wide. A finger too far off to reach a point is not worked out, and counts as the palm, which is
 * what it has melted into by there. So no seam shows where it drops out. */
export function grown(palm: Shape, fingers: readonly { readonly shape: Shape; readonly k: number; readonly from: Vector3; readonly to: Vector3; readonly radius: number }[], fold: number): Shape {
  const all = fingers.map(({ shape, k, from, to, radius }) => {
    const middle = from.clone().lerp(to, 0.5);
    return { shape, k, x: middle.x, y: middle.y, z: middle.z, reach: from.distanceTo(to) / 2 + radius + k };
  });
  return (x, y, z) => {
    const hand = palm(x, y, z);
    let d = hand;
    for (let n = 0; n < all.length; n += 1) {
      const each = all[n] as (typeof all)[number];
      const dx = x - each.x;
      const dy = y - each.y;
      const dz = z - each.z;
      const least = hand + each.reach;
      const off = least > 0 && dx * dx + dy * dy + dz * dz > least * least;
      d = melt(d, off ? hand : melt(each.shape(x, y, z), hand, each.k), fold);
    }
    return d;
  };
}

/** Cells to a block. A block far from the surface is not looked into. */
const BLOCK = 8;

/** Lets the page draw and answer once the work since the last rest took 8 ms. */
function rests(): () => Promise<void> | undefined {
  let since = performance.now();
  return () => {
    if (performance.now() - since < 8) return undefined;
    return new Promise((go) =>
      setTimeout(() => {
        since = performance.now();
        go();
      })
    );
  };
}

/** The surface of `shape` inside `from` to `to`, in cells of `cell` mm. The page goes on meanwhile. */
export async function skin(shape: Shape, from: readonly [number, number, number], to: readonly [number, number, number], cell: number): Promise<BufferGeometry> {
  const rest = rests();
  const [nx, ny, nz] = [0, 1, 2].map((k) => Math.ceil(((to[k] as number) - (from[k] as number)) / cell / BLOCK) * BLOCK + 1) as [number, number, number];
  const [x0, y0, z0] = from;
  const [row, layer] = [nx, nx * ny];
  const far = new Float32Array(layer * nz).fill(1);
  /** Fills the block of `size` cells at `bx`, `by` and `bz`, and looks closer where the surface is. */
  const fill = (bx: number, by: number, bz: number, size: number) => {
    const middle = shape(x0 + (bx + size / 2) * cell, y0 + (by + size / 2) * cell, z0 + (bz + size / 2) * cell);
    if (Math.abs(middle) < (size / 2) * cell * 1.9) {
      if (size > 2) {
        const half = size / 2;
        for (let k = 0; k < 8; k += 1) fill(bx + (k & 1) * half, by + ((k >> 1) & 1) * half, bz + (k >> 2) * half, half);
        return;
      }
      for (let z = bz; z < Math.min(nz, bz + size); z += 1)
        for (let y = by; y < Math.min(ny, by + size); y += 1) for (let x = bx; x < Math.min(nx, bx + size); x += 1) far[x + y * row + z * layer] = shape(x0 + x * cell, y0 + y * cell, z0 + z * cell);
      return;
    }
    if (middle > 0) return;
    for (let z = bz; z < Math.min(nz, bz + size); z += 1) for (let y = by; y < Math.min(ny, by + size); y += 1) far.fill(-1, bx + y * row + z * layer, Math.min(nx, bx + size) + y * row + z * layer);
  };
  for (let bz = 0; bz < nz; bz += BLOCK)
    for (let by = 0; by < ny; by += BLOCK) {
      await rest();
      for (let bx = 0; bx < nx; bx += BLOCK) fill(bx, by, bz, BLOCK);
    }
  // One point in each cell the surface crosses, in the middle of where it crosses the cell's edges.
  const points: number[] = [];
  const at = new Int32Array(layer * nz).fill(-1);
  const faces: number[] = [];
  const steps = [1, row, layer] as const;
  for (let z = 0; z < nz - 1; z += 1) {
    await rest();
    for (let y = 0; y < ny - 1; y += 1)
      for (let x = 0; x < nx - 1; x += 1) {
        const here = x + y * row + z * layer;
        // Most cells lie wholly inside or outside.
        const inner = (far[here] as number) < 0;
        if (
          inner === (far[here + 1] as number) < 0 && inner === (far[here + row] as number) < 0 && inner === (far[here + row + 1] as number) < 0 &&
          inner === (far[here + layer] as number) < 0 && inner === (far[here + layer + 1] as number) < 0 && inner === (far[here + layer + row] as number) < 0 && inner === (far[here + layer + row + 1] as number) < 0
        )
          continue;
        let sx = 0;
        let sy = 0;
        let sz = 0;
        let n = 0;
        for (let axis = 0; axis < 3; axis += 1) {
          const [u, v] = [(axis + 1) % 3, (axis + 2) % 3];
          for (let corner = 0; corner < 4; corner += 1) {
            const du = corner & 1;
            const dv = corner >> 1;
            const a = here + du * (steps[u] as number) + dv * (steps[v] as number);
            const fa = far[a] as number;
            const fb = far[a + (steps[axis] as number)] as number;
            if (fa < 0 === fb < 0) continue;
            const t = fa / (fa - fb);
            sx += axis === 0 ? t : u === 0 ? du : dv;
            sy += axis === 1 ? t : u === 1 ? du : dv;
            sz += axis === 2 ? t : u === 2 ? du : dv;
            n += 1;
          }
        }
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
  }
  // Each point goes onto the surface itself, and the surface's own slope is its normal.
  const normals = new Float32Array(points.length);
  const e = cell * 0.4;
  for (let k = 0; k < points.length; k += 3) {
    if (k % 600 === 0) await rest();
    const [x, y, z] = [points[k] as number, points[k + 1] as number, points[k + 2] as number];
    // Four corners of a cube say as much as the six sides around the point.
    const a = shape(x + e, y - e, z - e);
    const b = shape(x - e, y - e, z + e);
    const c = shape(x - e, y + e, z - e);
    const d = shape(x + e, y + e, z + e);
    const gx = a - b - c + d;
    const gy = c + d - a - b;
    const gz = b + d - a - c;
    const long = Math.sqrt(gx * gx + gy * gy + gz * gz) || 1;
    const off = Math.max(-cell / 2, Math.min(cell / 2, (a + b + c + d) / 4));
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
