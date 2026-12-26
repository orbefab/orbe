// A milky body that spreads the light of the LEDs behind it, such as the band around a knob, a
// lampshade or the cover of an LED strip. Each vertex of the body holds how much of each LED's
// light reaches it, worked out once. A frame then only mixes the LEDs' own colours by those
// shares, and only when one of them changed, so the body glows with no light in the scene and no
// drawing pass of its own.
import {
  AdditiveBlending,
  Box3,
  BufferAttribute,
  BufferGeometry,
  type Color,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  type Object3D,
  PlaneGeometry,
  Raycaster,
  Triangle,
  Vector3,
} from "three";
import { TessellateModifier } from "three/addons/modifiers/TessellateModifier.js";
import { pixelDuty } from "./glow";

/** One LED behind a body, as its glow shows this frame. */
export interface Lamp {
  readonly material: MeshStandardMaterial;
  /** The middle of its lens, in the viewer's world. */
  readonly at: Vector3;
}

/** For each point, the lamps that reach it and the share of each one's light it shows: point `p`
 * has entries `from[p]` up to `from[p + 1]`. */
interface Shares {
  readonly from: Uint32Array;
  readonly lamp: Uint16Array;
  readonly share: Float32Array;
}

/** A surface the lamps' light lands on, and the colours it shows, one per vertex. */
interface Lit {
  readonly shares: Shares;
  /** The mix of the lamps as their faces show, for the body. */
  readonly face?: BufferAttribute;
  /** The mix of the light they give off, for the halo and the table. */
  readonly light?: BufferAttribute;
}

export interface DiffuseBinding {
  readonly lamps: readonly Lamp[];
  readonly surfaces: readonly Lit[];
  /** The body's meshes, whose light the halo reads. */
  readonly meshes: readonly Mesh[];
  /** The body's light alone, black where it is dark, for the halo's pass. */
  readonly light: MeshBasicMaterial;
  /** The glow on the table, or undefined when the scene shows none. */
  readonly table: Mesh | undefined;
  /** The lamps' colours the surfaces show now, three a lamp. */
  readonly shown: Float32Array;
  /** Whether any lamp is lit. */
  lit: boolean;
}

/** A share under this is no light: under one step of a screen's 255 at full. */
const LEAST = 1 / 2000;
/** How much of its own colour a dark milky body shows. A white one at its full colour under the
 * stage's lights reads as lit. */
const DARK_BODY = 0.42;
/** The table's cell, in mm, and how far past the body its glow reaches. */
const CELL_MM = 4;
const REACH_MM = 56;
/** How bright the table shows the light that lands on it. A camera set for a lit room would show
 * less, and an eye in a dim one more. */
const TABLE = 2;

function shares(points: number, lamps: number, at: (point: number, lamp: number) => number): Shares {
  const from = new Uint32Array(points + 1);
  const lamp: number[] = [];
  const share: number[] = [];
  for (let point = 0; point < points; point += 1) {
    for (let k = 0; k < lamps; k += 1) {
      const part = at(point, k);
      if (part < LEAST) continue;
      lamp.push(k);
      share.push(part);
    }
    from[point + 1] = lamp.length;
  }
  return { from, lamp: Uint16Array.from(lamp), share: Float32Array.from(share) };
}

/** How much of the light of each of `lamps` shows at each of `points`, which `spread` mm along
 * the body has fallen to 61 percent, as a bell curve. Every lamp at one colour gives the body
 * that colour at its brightest point and nowhere more. */
export function spreadShares(points: readonly Vector3[], lamps: readonly Vector3[], spread: number): Shares {
  const bell = (point: number, lamp: number) =>
    Math.exp(-(points[point] as Vector3).distanceToSquared(lamps[lamp] as Vector3) / (2 * spread * spread));
  let most = 0;
  for (let point = 0; point < points.length; point += 1) {
    let sum = 0;
    for (let lamp = 0; lamp < lamps.length; lamp += 1) sum += bell(point, lamp);
    most = Math.max(most, sum);
  }
  return shares(points.length, lamps.length, (point, lamp) => bell(point, lamp) / most);
}

/** Mixes `colours`, three a lamp, into `into`, three a point. */
export function mix({ from, lamp, share }: Shares, colours: Float32Array, into: Float32Array): void {
  for (let point = 0; point + 1 < from.length; point += 1) {
    let r = 0;
    let g = 0;
    let b = 0;
    for (let k = from[point] as number; k < (from[point + 1] as number); k += 1) {
      const at = (lamp[k] as number) * 3;
      const part = share[k] as number;
      r += part * (colours[at] as number);
      g += part * (colours[at + 1] as number);
      b += part * (colours[at + 2] as number);
    }
    into[point * 3] = r;
    into[point * 3 + 1] = g;
    into[point * 3 + 2] = b;
  }
}

/** The body's glow in its own material: the mix at each vertex is light the surface gives off,
 * and the room's light on it fades as the glow grows, as an LED's lens does. */
function glowing(material: MeshStandardMaterial): void {
  material.color.multiplyScalar(DARK_BODY);
  // The part's model may draw the body see-through to show LEDs that shine through. This one
  // shows their light itself, and a milky body hides them.
  material.transparent = false;
  material.opacity = 1;
  material.depthWrite = true;
  material.toneMapped = false;
  material.onBeforeCompile = (shader) => {
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nattribute vec3 glow;\nvarying vec3 vGlow;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvGlow = glow;");
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vGlow;")
      .replace("#include <color_fragment>", "#include <color_fragment>\ndiffuseColor.rgb *= 1.0 - min(max(vGlow.r, max(vGlow.g, vGlow.b)), 1.0);")
      .replace("#include <emissivemap_fragment>", "#include <emissivemap_fragment>\ntotalEmissiveRadiance += vGlow;");
  };
  material.customProgramCacheKey = () => "diffuse";
}

/** `geometry`, a copy of its own, with no edge longer than `edge` in the world, so a flat panel
 * has vertices to hold the mix. */
function fine(geometry: BufferGeometry, scale: number, edge: number): BufferGeometry {
  const position = geometry.getAttribute("position");
  const index = geometry.index;
  const count = index?.count ?? position.count;
  const corner = [new Vector3(), new Vector3(), new Vector3()] as const;
  let longest = 0;
  for (let k = 0; k + 2 < count; k += 3) {
    corner.forEach((point, n) => point.fromBufferAttribute(position, index === null ? k + n : index.getX(k + n)));
    longest = Math.max(longest, corner[0].distanceTo(corner[1]), corner[1].distanceTo(corner[2]), corner[2].distanceTo(corner[0]));
  }
  return longest * scale <= edge ? geometry.clone() : new TessellateModifier(edge / scale, 8).modify(geometry);
}

/** The light that leaves the body: each triangle of it that faces out, as one point. */
interface Patch {
  readonly at: Vector3;
  readonly normal: Vector3;
  readonly area: number;
}

/** The triangles of `meshes` with nothing of `part` in front of them. */
function patches(meshes: readonly Mesh[], part: Object3D): Patch[] {
  const found: Patch[] = [];
  const ray = new Raycaster();
  const triangle = new Triangle();
  const start = new Vector3();
  for (const mesh of meshes) {
    const position = mesh.geometry.getAttribute("position");
    const index = mesh.geometry.index;
    const count = index?.count ?? position.count;
    for (let k = 0; k + 2 < count; k += 3) {
      const [a, b, c] = [k, k + 1, k + 2].map((n) =>
        new Vector3().fromBufferAttribute(position, index === null ? n : index.getX(n)).applyMatrix4(mesh.matrixWorld)
      ) as [Vector3, Vector3, Vector3];
      triangle.set(a, b, c);
      const area = triangle.getArea();
      if (!(area > 0)) continue;
      const at = triangle.getMidpoint(new Vector3());
      const normal = triangle.getNormal(new Vector3());
      // From just inside the body, so a wall flush against it is still in front.
      ray.set(start.copy(at).addScaledVector(normal, -0.01), normal);
      // A double-sided body meets the ray with the triangle's own face first.
      const covered = ray.intersectObject(part, true).some((hit) => hit.object.visible && !(hit.object === mesh && hit.distance < 0.02));
      if (!covered) found.push({ at, normal, area });
    }
  }
  return found;
}

/** The glow on the table under a body that spreads `lamps`' light: a grid of points, each lit by
 * every patch of the body that sees it, by the cosine at both ends over the distance squared. */
function tableGlow(meshes: readonly Mesh[], part: Object3D, lamps: readonly Vector3[], spread: number, y: number): { mesh: Mesh; lit: Lit } {
  const from = patches(meshes, part);
  const box = new Box3();
  for (const mesh of meshes) box.expandByObject(mesh);
  const [width, depth] = [box.max.x - box.min.x + 2 * REACH_MM, box.max.z - box.min.z + 2 * REACH_MM];
  const [across, along] = [Math.ceil(width / CELL_MM), Math.ceil(depth / CELL_MM)];
  const geometry = new PlaneGeometry(width, depth, across, along).rotateX(-Math.PI / 2);
  geometry.translate((box.min.x + box.max.x) / 2, y, (box.min.z + box.max.z) / 2);
  const position = geometry.getAttribute("position");
  const body = spreadShares(from.map((patch) => patch.at), lamps, spread);
  const reached = new Float32Array(position.count * lamps.length);
  const to = new Vector3();
  const point = new Vector3();
  for (let p = 0; p < position.count; p += 1) {
    point.fromBufferAttribute(position, p);
    // The light fades to nothing at the grid's edge, which would show as a line.
    const edge = Math.min(point.x - box.min.x, box.max.x - point.x, point.z - box.min.z, box.max.z - point.z) + REACH_MM;
    const fade = Math.min(1, edge / 20);
    for (const [n, { at, normal, area }] of from.entries()) {
      to.subVectors(point, at);
      const far = to.length();
      const leaving = to.dot(normal) / far;
      const landing = -to.y / far;
      if (leaving <= 0 || landing <= 0) continue;
      const part = (TABLE * fade * leaving * landing * area) / (Math.PI * far * far);
      for (let k = body.from[n] as number; k < (body.from[n + 1] as number); k += 1) {
        const at = p * lamps.length + (body.lamp[k] as number);
        reached[at] = (reached[at] as number) + part * (body.share[k] as number);
      }
    }
  }
  const light = new BufferAttribute(new Float32Array(position.count * 3), 3);
  geometry.setAttribute("color", light);
  geometry.deleteAttribute("normal");
  geometry.deleteAttribute("uv");
  const material = new MeshBasicMaterial({ vertexColors: true, blending: AdditiveBlending, transparent: true, depthWrite: false, fog: false, toneMapped: false });
  const mesh = new Mesh(geometry, material);
  mesh.name = "stage-glow";
  mesh.renderOrder = -10;
  return { mesh, lit: { shares: shares(position.count, lamps.length, (p, lamp) => reached[p * lamps.length + lamp] as number), light } };
}

/** Turns `node`, a milky body of `part`, into one that shows the light of `lamps`, which runs
 * `spread` mm along it. `table` is the height in the world of a table its light falls on, if one
 * shows it. The node's materials must be its own. */
export function diffuse(node: Object3D, part: Object3D, lamps: readonly Lamp[], spread: number, table: number | undefined): DiffuseBinding {
  const at = lamps.map((lamp) => lamp.at);
  const surfaces: Lit[] = [];
  const meshes: Mesh[] = [];
  node.updateWorldMatrix(true, true);
  node.traverse((mesh) => {
    if (!(mesh instanceof Mesh) || !(mesh.material instanceof MeshStandardMaterial)) return;
    mesh.geometry = fine(mesh.geometry, mesh.matrixWorld.getMaxScaleOnAxis(), spread / 2);
    const position = mesh.geometry.getAttribute("position");
    const points = Array.from({ length: position.count }, (_, k) => new Vector3().fromBufferAttribute(position, k).applyMatrix4(mesh.matrixWorld));
    const face = new BufferAttribute(new Float32Array(position.count * 3), 3);
    const light = new BufferAttribute(new Float32Array(position.count * 3), 3);
    mesh.geometry.setAttribute("glow", face);
    mesh.geometry.setAttribute("color", light);
    glowing(mesh.material);
    surfaces.push({ shares: spreadShares(points, at, spread), face, light });
    meshes.push(mesh);
  });
  const glow = table === undefined ? undefined : tableGlow(meshes, part, at, spread, table);
  if (glow !== undefined) surfaces.push(glow.lit);
  const light = new MeshBasicMaterial({ vertexColors: true, fog: false, toneMapped: false });
  return { lamps, surfaces, meshes, light, table: glow?.mesh, shown: new Float32Array(lamps.length * 3), lit: false };
}

const faces = new Float32Array(3 * 1024);
const lights = new Float32Array(3 * 1024);

/** Shows on `binding` what its lamps' glows show now. A frame that changed none of them does
 * nothing. */
export function poseDiffuse(binding: DiffuseBinding): void {
  const { lamps, shown } = binding;
  let changed = false;
  let lit = false;
  for (const [k, { material }] of lamps.entries()) {
    const { r, g, b } = material.emissive as Color;
    // An LED lit by its current can pass its full light, which a screen cannot show.
    const face = Math.min(material.emissiveIntensity, 1);
    const light = pixelDuty(face);
    if (face > 0) lit = true;
    for (const [n, channel] of [r, g, b].entries()) {
      const at = k * 3 + n;
      faces[at] = channel * face;
      lights[at] = channel * light;
      if (shown[at] !== faces[at]) {
        shown[at] = faces[at] as number;
        changed = true;
      }
    }
  }
  if (!changed) return;
  binding.lit = lit;
  for (const { shares, face, light } of binding.surfaces) {
    if (face !== undefined) {
      mix(shares, faces, face.array as Float32Array);
      face.needsUpdate = true;
    }
    if (light !== undefined) {
      mix(shares, lights, light.array as Float32Array);
      light.needsUpdate = true;
    }
  }
  if (binding.table !== undefined) binding.table.visible = lit;
}

export function disposeDiffuse(binding: DiffuseBinding): void {
  for (const mesh of binding.meshes) mesh.geometry.dispose();
  binding.light.dispose();
  binding.table?.geometry.dispose();
  (binding.table?.material as MeshBasicMaterial | undefined)?.dispose();
}
