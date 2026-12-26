// Trial. Draws a scene in plain JavaScript into an RGBA buffer, so a page needs no graphics card
// and a clip needs no browser. Lengths are mm, +Z up. A matrix is 12 numbers, three rows of four.

export const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0];

export function times(a, b) {
  const out = new Array(12);
  for (let r = 0; r < 12; r += 4)
    for (let c = 0; c < 4; c++)
      out[r + c] = a[r] * b[c] + a[r + 1] * b[4 + c] + a[r + 2] * b[8 + c] + (c === 3 ? a[r + 3] : 0);
  return out;
}

export const quaternion = (x, y, z, w, at = [0, 0, 0]) => [
  1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w), at[0],
  2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w), at[1],
  2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y), at[2],
];

/** A layout's `at` and `rotate`: about fixed X, then Y, then Z, in degrees. */
export function placed({ at, rotate }) {
  const [[sx, cx], [sy, cy], [sz, cz]] = rotate.map((deg) => [Math.sin(deg * Math.PI / 180), Math.cos(deg * Math.PI / 180)]);
  return [
    cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx, at[0],
    sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx, at[1],
    -sy, cy * sx, cy * cx, at[2],
  ];
}

const linear = (v) => Math.round(255 * (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055));

/** A GLB's triangles by node name, in mm and the part's frame: `{ name, at, points, colors }`. */
export function readGlb(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const length = view.getUint32(12, true);
  const doc = JSON.parse(new TextDecoder().decode(bytes.subarray(20, 20 + length)));
  const data = 28 + length;
  const read = (index) => {
    const a = doc.accessors[index], b = doc.bufferViews[a.bufferView];
    const n = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4 }[a.type], size = { 5121: 1, 5123: 2, 5125: 4, 5126: 4 }[a.componentType];
    const get = { 5121: "getUint8", 5123: "getUint16", 5125: "getUint32", 5126: "getFloat32" }[a.componentType];
    const from = data + (b.byteOffset ?? 0) + (a.byteOffset ?? 0), stride = b.byteStride ?? n * size;
    const out = new Float64Array(a.count * n);
    for (let i = 0; i < a.count; i++) for (let k = 0; k < n; k++) out[i * n + k] = view[get](from + i * stride + k * size, true);
    return out;
  };
  const found = [];
  const walk = (index, above, name) => {
    const node = doc.nodes[index];
    const [x, y, z, w] = node.rotation ?? [0, 0, 0, 1];
    const world = times(above, quaternion(x, y, z, w, node.translation ?? [0, 0, 0]));
    const own = node.name === "horn" ? "horn" : name;
    for (const { attributes, indices, material } of node.mesh === undefined ? [] : doc.meshes[node.mesh].primitives) {
      const p = read(attributes.POSITION), order = read(indices), points = new Float64Array(order.length * 3);
      order.forEach((v, i) => {
        for (let r = 0; r < 3; r++) points[i * 3 + r] = 1000 * (world[r * 4] * p[v * 3] + world[r * 4 + 1] * p[v * 3 + 1] + world[r * 4 + 2] * p[v * 3 + 2] + world[r * 4 + 3]);
      });
      const color = (doc.materials?.[material]?.pbrMetallicRoughness?.baseColorFactor ?? [0.6, 0.6, 0.6]).slice(0, 3).map(linear);
      found.push({ node: own, points, color });
    }
    for (const child of node.children ?? []) walk(child, world, own);
  };
  // glTF has +Y up, and the root's own turn made it so: turn it back to +Z up.
  const up = [1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 0];
  for (const root of doc.scenes[doc.scene ?? 0].nodes) walk(root, up, "");
  return found;
}

export class Canvas {
  constructor(width, height) {
    Object.assign(this, { width, height });
    this.rgba = new Uint8ClampedArray(width * height * 4);
    this.depth = new Float32Array(width * height);
  }

  /** Looks at `at` from `far` mm away, `turn` degrees round and `up` degrees above. */
  look(at, turn, up, far, zoom = 1.6) {
    const [st, ct, su, cu] = [Math.sin(turn * Math.PI / 180), Math.cos(turn * Math.PI / 180), Math.sin(up * Math.PI / 180), Math.cos(up * Math.PI / 180)];
    const right = [ct, st, 0], front = [-st * cu, ct * cu, -su], top = [-st * su, ct * su, cu];
    const eye = at.map((v, k) => v - front[k] * far);
    const row = (a) => [...a, -(a[0] * eye[0] + a[1] * eye[1] + a[2] * eye[2])];
    this.camera = [...row(right), ...row(top), ...row(front)];
    this.scale = zoom * this.height;
  }

  clear() {
    this.depth.fill(0);
    const { rgba, width, height } = this;
    for (let y = 0, i = 0; y < height; y++) {
      const t = y / height, r = 236 - 26 * t, g = 240 - 24 * t, b = 246 - 20 * t;
      for (let x = 0; x < width; x++) { rgba[i++] = r; rgba[i++] = g; rgba[i++] = b; rgba[i++] = 255; }
    }
  }

  /** Copies what is drawn, or puts it back, so what stands still is drawn once. */
  keep() { this.kept = [this.rgba.slice(), this.depth.slice()]; }
  back() { this.rgba.set(this.kept[0]); this.depth.set(this.kept[1]); }

  mesh(points, color, world) {
    const m = times(this.camera, world), { width, height, scale } = this;
    const cx = width / 2, cy = height / 2, s = new Float64Array(9);
    for (let i = 0; i < points.length; i += 9) {
      let near = false;
      for (let k = 0; k < 3; k++) {
        const x = points[i + k * 3], y = points[i + k * 3 + 1], z = points[i + k * 3 + 2];
        const d = m[8] * x + m[9] * y + m[10] * z + m[11];
        if (d < 5) { near = true; break; }
        s[k * 3] = cx + scale * (m[0] * x + m[1] * y + m[2] * z + m[3]) / d;
        s[k * 3 + 1] = cy - scale * (m[4] * x + m[5] * y + m[6] * z + m[7]) / d;
        s[k * 3 + 2] = 1 / d;
      }
      if (near) continue;
      const area = (s[3] - s[0]) * (s[7] - s[1]) - (s[6] - s[0]) * (s[4] - s[1]);
      if (area === 0) continue;
      // The light comes from above the viewer's left shoulder, by the face's own direction.
      const ax = points[i + 3] - points[i], ay = points[i + 4] - points[i + 1], az = points[i + 5] - points[i + 2];
      const bx = points[i + 6] - points[i], by = points[i + 7] - points[i + 1], bz = points[i + 8] - points[i + 2];
      const nx = ay * bz - az * by, ny = az * bx - ax * bz, nz = ax * by - ay * bx;
      const wx = world[0] * nx + world[1] * ny + world[2] * nz, wy = world[4] * nx + world[5] * ny + world[6] * nz, wz = world[8] * nx + world[9] * ny + world[10] * nz;
      const size = Math.hypot(wx, wy, wz) || 1;
      const lit = Math.min(1.08, 0.62 + 0.3 * Math.max(0, wz / size) + 0.22 * Math.abs((-0.45 * wx - 0.85 * wy) / size));
      this.fill(s, area, color[0] * lit, color[1] * lit, color[2] * lit);
    }
  }

  fill(s, area, r, g, b) {
    const { width, height, rgba, depth } = this;
    const x0 = Math.max(0, Math.ceil(Math.min(s[0], s[3], s[6]) - 0.5)), x1 = Math.min(width - 1, Math.floor(Math.max(s[0], s[3], s[6]) - 0.5));
    const y0 = Math.max(0, Math.ceil(Math.min(s[1], s[4], s[7]) - 0.5)), y1 = Math.min(height - 1, Math.floor(Math.max(s[1], s[4], s[7]) - 0.5));
    if (x0 > x1 || y0 > y1) return;
    const a = 1 / area;
    const ux = (s[7] - s[1]) * a, uy = -(s[6] - s[0]) * a, vx = -(s[4] - s[1]) * a, vy = (s[3] - s[0]) * a;
    const d1 = s[5] - s[2], d2 = s[8] - s[2];
    for (let y = y0; y <= y1; y++) {
      for (let x = x0; x <= x1; x++) {
        const px = x + 0.5 - s[0], py = y + 0.5 - s[1], u = px * ux + py * uy, v = px * vx + py * vy;
        if (u < 0 || v < 0 || u + v > 1) continue;
        const d = s[2] + u * d1 + v * d2, i = y * width + x;
        if (d <= depth[i]) continue;
        depth[i] = d;
        rgba[i * 4] = r; rgba[i * 4 + 1] = g; rgba[i * 4 + 2] = b;
      }
    }
  }

  /** A wire from `a` to `b` in the scene, `size` mm thick. */
  line(a, b, color, size = 1.2) {
    const m = this.camera, eye = (p) => [0, 4, 8].map((r) => m[r] * p[0] + m[r + 1] * p[1] + m[r + 2] * p[2] + m[r + 3]);
    const p = eye(a), q = eye(b);
    if (p[2] < 5 || q[2] < 5) return;
    const at = (e, k) => (k ? this.height / 2 - this.scale * e[1] / e[2] : this.width / 2 + this.scale * e[0] / e[2]);
    const [x0, y0, x1, y1] = [at(p, 0), at(p, 1), at(q, 0), at(q, 1)], long = Math.hypot(x1 - x0, y1 - y0) || 1;
    const w0 = Math.max(0.6, size * this.scale / p[2] / 2), w1 = Math.max(0.6, size * this.scale / q[2] / 2);
    const nx = (y0 - y1) / long, ny = (x1 - x0) / long, d0 = 1 / p[2] + 1e-6, d1 = 1 / q[2] + 1e-6;
    const quad = [[x0 + nx * w0, y0 + ny * w0, d0], [x0 - nx * w0, y0 - ny * w0, d0], [x1 + nx * w1, y1 + ny * w1, d1], [x1 - nx * w1, y1 - ny * w1, d1]];
    for (const [i, j, k] of [[0, 1, 2], [1, 3, 2]]) {
      const s = [...quad[i], ...quad[j], ...quad[k]];
      const area = (s[3] - s[0]) * (s[7] - s[1]) - (s[6] - s[0]) * (s[4] - s[1]);
      if (area !== 0) this.fill(s, area, ...color);
    }
  }
}
