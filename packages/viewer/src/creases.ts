// Each triangle's distance to the sharp outer edges it touches, so a surface can round them as it
// is lit. A model's corners are razor sharp, and a real part's never are: the thin line of light
// along a rounded edge is most of what tells a solid thing from a flat one.
import { BufferAttribute, type BufferGeometry } from "three";

const FAR = 1000;
/** Two faces that turn less than this are one curved surface. */
const SHARP = Math.cos((28 * Math.PI) / 180);

const done = new WeakMap<BufferGeometry, BufferGeometry>();

/** `geometry` with a `crease` attribute, the distance of each corner to its triangle's three
 * edges in mm, or far for an edge that is not a sharp outer one. `scale` is mm for one unit. */
export function withCreases(geometry: BufferGeometry, scale: number): BufferGeometry {
  const ready = done.get(geometry);
  if (ready !== undefined) return ready;
  const flat = geometry.index === null ? geometry.clone() : geometry.toNonIndexed();
  const at = flat.getAttribute("position");
  const shade = flat.getAttribute("normal");
  const count = at.count / 3;
  const crease = new Float32Array(at.count * 3).fill(FAR);
  const keys = new Map<string, number>();
  const ids = new Int32Array(at.count);
  const cell = 0.002 / scale;
  for (let k = 0; k < at.count; k += 1) {
    const key = `${Math.round(at.getX(k) / cell)},${Math.round(at.getY(k) / cell)},${Math.round(at.getZ(k) / cell)}`;
    let id = keys.get(key);
    if (id === undefined) keys.set(key, (id = keys.size));
    ids[k] = id;
  }
  const normals = new Float32Array(count * 3);
  const areas = new Float32Array(count);
  for (let t = 0; t < count; t += 1) {
    const [a, b, c] = [3 * t, 3 * t + 1, 3 * t + 2];
    const [ux, uy, uz] = [at.getX(b) - at.getX(a), at.getY(b) - at.getY(a), at.getZ(b) - at.getZ(a)];
    const [vx, vy, vz] = [at.getX(c) - at.getX(a), at.getY(c) - at.getY(a), at.getZ(c) - at.getZ(a)];
    const [nx, ny, nz] = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    const long = Math.hypot(nx, ny, nz);
    areas[t] = long;
    if (long > 0) normals.set([nx / long, ny / long, nz / long], 3 * t);
  }
  const edges = new Map<number, number>();
  const total = keys.size;
  const mark = (corner: number) => {
    // `corner` is the vertex opposite the sharp edge, whose distance is the triangle's height.
    const t = Math.floor(corner / 3);
    const slot = corner % 3;
    const [p, q] = [3 * t + ((slot + 1) % 3), 3 * t + ((slot + 2) % 3)];
    const base = Math.hypot(at.getX(p) - at.getX(q), at.getY(p) - at.getY(q), at.getZ(p) - at.getZ(q));
    const height = base > 0 ? ((areas[t] as number) / base) * scale : FAR;
    crease[3 * p + slot] = 0;
    crease[3 * q + slot] = 0;
    crease[3 * corner + slot] = height;
  };
  for (let corner = 0; corner < at.count; corner += 1) {
    const t = Math.floor(corner / 3);
    if ((areas[t] as number) === 0) continue;
    const slot = corner % 3;
    const p = ids[3 * t + ((slot + 1) % 3)] as number;
    const q = ids[3 * t + ((slot + 2) % 3)] as number;
    const key = Math.min(p, q) * total + Math.max(p, q);
    const other = edges.get(key);
    if (other === undefined) {
      edges.set(key, corner);
      continue;
    }
    const o = Math.floor(other / 3);
    const [nx, ny, nz] = [normals[3 * t] as number, normals[3 * t + 1] as number, normals[3 * t + 2] as number];
    const turn = nx * (normals[3 * o] as number) + ny * (normals[3 * o + 1] as number) + nz * (normals[3 * o + 2] as number);
    if (turn > SHARP) continue;
    const from = 3 * t + ((slot + 1) % 3);
    // A curved surface shares the normal at a corner on both sides, however coarse its facets.
    if (shade !== undefined) {
      const same = [0, 1, 2].map((k) => 3 * o + k).find((k) => ids[k] === ids[from]);
      if (same !== undefined && shade.getX(from) * shade.getX(same) + shade.getY(from) * shade.getY(same) + shade.getZ(from) * shade.getZ(same) > 0.97) continue;
    }
    const rise = (at.getX(other) - at.getX(from)) * nx + (at.getY(other) - at.getY(from)) * ny + (at.getZ(other) - at.getZ(from)) * nz;
    // An inner corner, such as a hole's floor, gathers shade and no light.
    if (rise > 0) continue;
    mark(corner);
    mark(other);
  }
  flat.setAttribute("crease", new BufferAttribute(crease, 3));
  done.set(geometry, flat);
  done.set(flat, flat);
  return flat;
}
