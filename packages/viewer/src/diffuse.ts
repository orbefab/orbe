// A milky body that shows the light of the LEDs behind it, such as the band around a knob, a
// lampshade or the cover of an LED strip. The scene build picks the LEDs and says how their light
// mixes (packages/session/src/built/diffuse.rs). Here each vertex of the body, and of a sheet on
// the table under it, holds its share of each LED, worked out once. A frame mixes the LEDs' own
// colours by those shares, and only when one of them changed.
import {
  AdditiveBlending,
  Box3,
  BufferAttribute,
  type BufferGeometry,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  type MeshStandardMaterial,
  type Object3D,
  PlaneGeometry,
  Vector3,
} from "three";
import { TessellateModifier } from "three/addons/modifiers/TessellateModifier.js";
import { pixelDuty, UNLIT } from "./glow";
import type { BuiltDiffuse } from "./protocol";

/** The colours of a surface's vertices, and how much of each LED each vertex shows, one LED after
 * another for each vertex. */
interface Lit {
  readonly shares: Float32Array;
  readonly colours: BufferAttribute;
}

export interface DiffuseBinding {
  /** Each LED's glow. */
  readonly lamps: readonly MeshStandardMaterial[];
  readonly bodies: readonly Lit[];
  readonly table: Lit;
  /** The sheet on the table that shows the light falling there. */
  readonly sheet: Mesh<PlaneGeometry, MeshBasicMaterial>;
  /** The geometries the binding made. */
  readonly made: readonly BufferGeometry[];
  /** The LEDs' colours the surfaces show now, three an LED. */
  readonly shown: Float32Array;
}

/** The sheet's cell, and how far past the body it reaches, in mm. */
const CELL_MM = 4;
const REACH_MM = 70;

/** The light an LED behind a milky body throws on the table, for each mm its light reaches along
 * the body, which is then lit over a larger face. Chosen by eye: a camera set for a lit room would
 * show less, and an eye in a dim one more. */
const TABLE_LIGHT = 1.8;

/** `geometry`'s vertices with the share `of` gives each LED at each, black until a frame. */
function lit(geometry: BufferGeometry, name: string, into: Matrix4, lamps: number, of: (point: Vector3, lamp: number) => number): Lit {
  const position = geometry.getAttribute("position");
  const shares = new Float32Array(position.count * lamps);
  const point = new Vector3();
  for (let vertex = 0; vertex < position.count; vertex += 1) {
    point.fromBufferAttribute(position, vertex).applyMatrix4(into);
    for (let lamp = 0; lamp < lamps; lamp += 1) shares[vertex * lamps + lamp] = of(point, lamp);
  }
  const colours = new BufferAttribute(new Float32Array(position.count * 3), 3);
  geometry.setAttribute(name, colours);
  return { shares, colours };
}

/** The glow in the body's own material: the mix at each vertex is light the surface gives off, and
 * the room's light on it fades as the glow grows, as on an LED's lens. */
function glowing(material: MeshStandardMaterial): void {
  material.color.multiplyScalar(UNLIT);
  material.toneMapped = false;
  material.onBeforeCompile = (shader) => {
    shader.vertexShader = `attribute vec3 glow;\nvarying vec3 vGlow;\n${shader.vertexShader}`.replace("#include <begin_vertex>", "#include <begin_vertex>\nvGlow = glow;");
    shader.fragmentShader = `varying vec3 vGlow;\n${shader.fragmentShader}`
      .replace("#include <color_fragment>", "#include <color_fragment>\ndiffuseColor.rgb *= 1.0 - min(max(vGlow.r, max(vGlow.g, vGlow.b)), 1.0);")
      .replace("#include <emissivemap_fragment>", "#include <emissivemap_fragment>\ntotalEmissiveRadiance += vGlow;");
  };
  material.customProgramCacheKey = () => "diffuse";
}

/** Makes `meshes`, the milky body `built` of the part drawn in `group`, show the light of `lamps`,
 * which are `built.lamps` in order. `table` is the height of the table in the world. The meshes'
 * materials must be their own. */
export function diffuse(built: BuiltDiffuse, meshes: readonly Mesh<BufferGeometry, MeshStandardMaterial>[], group: Object3D, lamps: readonly MeshStandardMaterial[], table: number): DiffuseBinding {
  const at = built.lamps.map((lamp) => new Vector3(...lamp.at));
  const reach = built.lamps.map((lamp) => lamp.reach);
  const into = new Matrix4().copy(group.matrixWorld).invert();
  const box = new Box3();
  const bodies = meshes.map((mesh) => {
    box.expandByObject(mesh);
    // A flat face needs vertices inside it to hold the mix.
    const edge = Math.min(...reach) / 2 / mesh.matrixWorld.getMaxScaleOnAxis();
    mesh.geometry = new TessellateModifier(edge, 8).modify(mesh.geometry);
    glowing(mesh.material);
    return lit(mesh.geometry, "glow", new Matrix4().multiplyMatrices(into, mesh.matrixWorld), lamps.length, (point, lamp) =>
      built.share * Math.exp(-point.distanceToSquared(at[lamp] as Vector3) / (2 * (reach[lamp] as number) ** 2)));
  });

  const [width, depth] = [box.max.x - box.min.x + 2 * REACH_MM, box.max.z - box.min.z + 2 * REACH_MM];
  const plane = new PlaneGeometry(width, depth, Math.ceil(width / CELL_MM), Math.ceil(depth / CELL_MM)).rotateX(-Math.PI / 2);
  plane.translate((box.min.x + box.max.x) / 2, table, (box.min.z + box.max.z) / 2);
  const start = at.map((point) => point.clone().applyMatrix4(group.matrixWorld));
  const way = built.lamps.map((lamp) => new Vector3(...lamp.way).transformDirection(group.matrixWorld));
  const to = new Vector3();
  const shares = lit(plane, "color", new Matrix4(), lamps.length, (point, lamp) => {
    // The light fades out by the sheet's edge, which would show as a line.
    const inside = REACH_MM + Math.min(point.x - box.min.x, box.max.x - point.x, point.z - box.min.z, box.max.z - point.z);
    const squared = to.subVectors(point, start[lamp] as Vector3).lengthSq();
    to.normalize();
    const facing = (1 + to.dot(way[lamp] as Vector3)) * Math.max(0, -to.y);
    const far = reach[lamp] as number;
    return (Math.min(1, inside / 40) * TABLE_LIGHT * far * facing) / (squared + far ** 2);
  });
  const sheet = new Mesh(plane, new MeshBasicMaterial({ vertexColors: true, blending: AdditiveBlending, transparent: true, depthWrite: false, toneMapped: false }));
  sheet.name = "stage-glow";
  sheet.renderOrder = -10;
  sheet.visible = false;
  return { lamps, bodies, table: shares, sheet, made: [...meshes.map((mesh) => mesh.geometry), plane], shown: new Float32Array(lamps.length * 3) };
}

/** Mixes `lamps`, three numbers an LED, into each vertex by its shares. */
function mix({ shares, colours }: Lit, lamps: Float32Array): void {
  const into = colours.array as Float32Array;
  for (let k = 0, share = 0; k < into.length; k += 3) {
    let [r, g, b] = [0, 0, 0];
    for (let lamp = 0; lamp < lamps.length; lamp += 3, share += 1) {
      const part = shares[share] as number;
      r += part * (lamps[lamp] as number);
      g += part * (lamps[lamp + 1] as number);
      b += part * (lamps[lamp + 2] as number);
    }
    into[k] = r;
    into[k + 1] = g;
    into[k + 2] = b;
  }
  colours.needsUpdate = true;
}

/** Shows on `binding` what its LEDs' glows show now. A frame that changed none does nothing. */
export function poseDiffuse({ lamps, bodies, table, sheet, shown }: DiffuseBinding): void {
  // An LED lit past its full current is still the brightest a screen can show.
  const faces = Float32Array.from(lamps.flatMap(({ emissive, emissiveIntensity }) => emissive.toArray().map((channel) => channel * Math.min(emissiveIntensity, 1))));
  if (faces.every((channel, k) => channel === shown[k])) return;
  shown.set(faces);
  for (const body of bodies) mix(body, faces);
  // The table gets the light the LEDs give, which is less than a dim one's face looks.
  mix(table, Float32Array.from(lamps.flatMap(({ emissive, emissiveIntensity }) => emissive.toArray().map((channel) => channel * pixelDuty(Math.min(emissiveIntensity, 1))))));
  sheet.visible = faces.some((channel) => channel > 0);
}

export function disposeDiffuse({ made, sheet }: DiffuseBinding): void {
  for (const geometry of made) geometry.dispose();
  sheet.material.dispose();
}
