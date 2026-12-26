// What the current's styles are drawn with: one tube along every link, in up to four passes, and
// small solids that ride along it.

import {
  BackSide,
  BufferGeometry,
  Color,
  ConeGeometry,
  DataTexture,
  DynamicDrawUsage,
  Float32BufferAttribute,
  FloatType,
  FrontSide,
  AdditiveBlending,
  InstancedBufferAttribute,
  InstancedBufferGeometry,
  Mesh,
  NormalBlending,
  PlaneGeometry,
  RGBAFormat,
  ShaderMaterial,
  SphereGeometry,
  Vector3,
} from "three";
import type { Course } from "./current-course";
import type { CurrentStyle, Line } from "./current-flow";
import { SOLID_FRAGMENT, SOLID_VERTEX, TUBE_FRAGMENT, TUBE_VERTEX } from "./current-shaders";
import type { Link } from "./protocol";

export const INK = "#ffc933";
const HOT = "#fff4cf";
const RIM = "#14161b";
/** What has no known current. */
const UNKNOWN = "#aab3c1";
/** The line inside a breadboard, where there is no wire to show the colour of. */
const STRIP = "#c98a12";

/** How much of a wire's line its black end holds, in mm, as `wire-mesh.tsx` draws it. */
const HELD_MM = 11.5;
/** Corners around the tube. */
const SIDES = 10;
/** A tube's round ends, as how wide and how far past the end each ring is, in radii. */
const CAPS = [
  [0, 1],
  [0.7, 0.7],
] as const;

/** One texel per link and row, as `current-shaders.ts` reads them. */
export class FlowTexture {
  readonly texture: DataTexture;
  private readonly data: Float32Array;
  constructor(readonly links: number) {
    this.data = new Float32Array(Math.max(1, links) * 2 * 4);
    this.texture = new DataTexture(this.data, Math.max(1, links), 2, RGBAFormat, FloatType);
  }
  set(link: number, strong: number, shown: number, way: number, moved: number, gap: number): void {
    this.data.set([strong, shown, way, moved], link * 4);
    this.data[(Math.max(1, this.links) + link) * 4] = gap;
  }
  sent(): void {
    this.texture.needsUpdate = true;
  }
}

/** A tube along each link's line, with rounded ends, all in one geometry. */
export function tubesOf(course: Course, links: readonly Link[]): BufferGeometry {
  const data: Record<string, number[]> = { position: [], aOut: [], aWay: [], aTint: [], aCap: [], aAlong: [], aLink: [], aInside: [], aHeld: [] };
  const index: number[] = [];
  const [way, out, over, at, next] = [new Vector3(), new Vector3(), new Vector3(), new Vector3(), new Vector3()];
  const tint = new Color();
  for (const [k, line] of course.lines.entries()) {
    const { points } = line as Line;
    if (points.length < 2) continue;
    const { from, ahead } = course.on[k] as Course["on"][number];
    tint.set(course.tints[k] ?? STRIP);
    const inside = links[k]?.kind === "strip" ? 1 : 0;
    const first = (data.aLink as number[]).length;
    const last = points.length - 1;
    out.set(0, 0, 0);
    const rings = [...CAPS.map((cap) => [0, cap[0], -cap[1]] as const), ...points.map((_, n) => [n, 1, 0] as const), ...[...CAPS].reverse().map((cap) => [last, cap[0], cap[1]] as const)];
    for (const [n, wide, past] of rings) {
      at.fromArray(points[n] as readonly number[] as number[]);
      way.fromArray(points[Math.min(n + 1, last)] as readonly number[] as number[]).sub(next.fromArray(points[Math.max(n - 1, 0)] as readonly number[] as number[])).normalize();
      if (out.lengthSq() === 0) out.set(Math.abs(way.y) > 0.9 ? 1 : 0, Math.abs(way.y) > 0.9 ? 0 : 1, 0);
      // Carried on from the ring before, so the tube never twists.
      out.addScaledVector(way, -out.dot(way)).normalize();
      over.crossVectors(way, out);
      const run = line.at[n] as number;
      const along = from + (ahead ? run : line.length - run);
      for (let side = 0; side < SIDES; side += 1) {
        const turn = (side / SIDES) * Math.PI * 2;
        const [c, s] = [Math.cos(turn), Math.sin(turn)];
        (data.position as number[]).push(at.x, at.y, at.z);
        (data.aOut as number[]).push(out.x * c + over.x * s, out.y * c + over.y * s, out.z * c + over.z * s);
        // Along the path, not the link, which may run the other way.
        (data.aWay as number[]).push(way.x, way.y, way.z);
        (data.aTint as number[]).push(tint.r, tint.g, tint.b);
        (data.aCap as number[]).push(wide, past);
        (data.aAlong as number[]).push(along);
        (data.aLink as number[]).push(k);
        (data.aInside as number[]).push(inside);
        (data.aHeld as number[]).push(links[k]?.kind === "wire" && Math.min(run, line.length - run) > HELD_MM ? 0 : 1);
      }
    }
    for (let ring = 0; ring < rings.length - 1; ring += 1) {
      for (let side = 0; side < SIDES; side += 1) {
        const [a, b] = [first + ring * SIDES + side, first + ring * SIDES + ((side + 1) % SIDES)];
        index.push(a, b, a + SIDES, b, b + SIDES, a + SIDES);
      }
    }
  }
  const geometry = new BufferGeometry();
  for (const [name, values] of Object.entries(data)) geometry.setAttribute(name, new Float32BufferAttribute(values, name === "aCap" ? 2 : name === "aAlong" || name === "aLink" || name === "aInside" || name === "aHeld" ? 1 : 3));
  geometry.setIndex(index);
  return geometry;
}

/** The order things draw in after the board: what dims it, what lies under a surface, what shows,
 * and what glows. */
const ORDER = { veil: 20, trace: 30, tube: 31, rim: 32, solid: 33, glow: 34 };

const still = (mesh: Mesh) => {
  mesh.frustumCulled = false;
  mesh.raycast = () => {};
  return mesh as Mesh<BufferGeometry, ShaderMaterial>;
};

interface TubeLook {
  readonly shader: 0 | 1 | 2 | 3;
  /** Its radius in mm for the least current, and what an ampere adds. */
  readonly wide: readonly [number, number];
  /** The least radius, in px. */
  readonly least: number;
  readonly glow: boolean;
  /** How wide its dark edge is, in px. */
  readonly rim: number;
}

/** How far under a surface a line may lie and still show through as a faint trace, in mm. A wire
 * lies this deep in its own black ends, and a leg in a small part. */
const REACH_MM = 3;

/** How each style draws its tube, how much it dims the board, and how much room one repeat of its
 * pattern takes, in mm. */
export const STYLES: Readonly<Record<CurrentStyle, { readonly tube: TubeLook; readonly dims: number; readonly gap: number }>> = {
  arrows: { tube: { shader: 0, wide: [0.22, 0.2], least: 0.7, glow: false, rim: 0 }, dims: 0, gap: 24 },
  light: { tube: { shader: 1, wide: [0.6, 0.55], least: 1.5, glow: true, rim: 0.8 }, dims: 0.3, gap: 30 },
  stripes: { tube: { shader: 2, wide: [0.62, 1.3], least: 1.9, glow: false, rim: 0.8 }, dims: 0, gap: 5 },
  path: { tube: { shader: 3, wide: [0.45, 0.85], least: 1.5, glow: false, rim: 1 }, dims: 0.5, gap: 20 },
};

/** The passes of one style's tube over the shared geometry. */
export function tubePasses(geometry: BufferGeometry, flow: FlowTexture, look: TubeLook): Mesh<BufferGeometry, ShaderMaterial>[] {
  const pass = (kind: 0 | 1 | 2 | 3) => {
    const material = new ShaderMaterial({
      defines: { STYLE: look.shader, PASS: kind },
      uniforms: {
        uFlow: { value: flow.texture },
        uLinks: { value: Math.max(1, flow.links) },
        uHigh: { value: 1 },
        uWide: { value: look.wide },
        uLeast: { value: look.least },
        uMore: { value: kind === 2 ? look.rim : 0 },
        uScale: { value: kind === 3 ? 2.5 : kind === 0 ? 0.8 : 1 },
        uReach: { value: kind === 0 ? REACH_MM : 0 },
        uInk: { value: new Color(look.shader === 0 ? STRIP : INK) },
        uHot: { value: new Color(HOT) },
        uRim: { value: new Color(RIM) },
        uShow: { value: kind === 2 ? 0.85 : 1 },
      },
      vertexShader: TUBE_VERTEX,
      fragmentShader: TUBE_FRAGMENT,
      transparent: true,
      depthWrite: kind === 1,
      side: kind === 2 ? BackSide : FrontSide,
      blending: kind === 3 ? AdditiveBlending : NormalBlending,
    });
    const mesh = still(new Mesh(geometry, material));
    mesh.renderOrder = [ORDER.trace, ORDER.tube, ORDER.rim, ORDER.glow][kind] as number;
    return mesh;
  };
  if (look.shader === 0) return [pass(0)];
  return [pass(0), pass(1), ...(look.rim > 0 ? [pass(2)] : []), ...(look.glow ? [pass(3)] : [])];
}

/** Many copies of one small solid with a dark edge, and a faint trace of each that lies just under
 * a surface. */
export class Solids {
  readonly meshes: readonly Mesh<BufferGeometry, ShaderMaterial>[];
  private readonly geometry = new InstancedBufferGeometry();
  private readonly at: InstancedBufferAttribute;
  private readonly way: InstancedBufferAttribute;
  private readonly size: InstancedBufferAttribute;
  private count = 0;

  constructor(kind: "arrow" | "dot", private readonly room: number) {
    const many = Math.max(1, room);
    // A radius of 1. An arrow points up its own Y.
    const shape = kind === "arrow" ? new ConeGeometry(1, 2.5, 14) : new SphereGeometry(1, 12, 8);
    const { geometry } = this;
    geometry.setIndex(shape.getIndex());
    for (const name of ["position", "normal"]) geometry.setAttribute(name, shape.getAttribute(name));
    this.at = new InstancedBufferAttribute(new Float32Array(many * 3), 3);
    this.way = new InstancedBufferAttribute(new Float32Array(many * 3), 3);
    this.size = new InstancedBufferAttribute(new Float32Array(many * 2), 2);
    for (const [name, attribute] of [["aAt", this.at], ["aWay", this.way], ["aSize", this.size]] as const) {
      attribute.setUsage(DynamicDrawUsage);
      geometry.setAttribute(name, attribute);
    }
    const arrow = kind === "arrow";
    this.meshes = ([["trace", ORDER.trace], ["solid", ORDER.solid], ["rim", ORDER.solid + 0.5]] as const).map(([pass, order]) => {
      const material = new ShaderMaterial({
        uniforms: {
          uHigh: { value: 1 },
          uLeast: { value: arrow ? 2.9 : 2 },
          uMore: { value: pass === "rim" ? 1.1 : 0 },
          uReach: { value: pass === "trace" ? REACH_MM : 0 },
          uInk: { value: new Color(pass === "rim" ? RIM : arrow ? INK : UNKNOWN) },
          uShow: { value: pass === "trace" ? 0.4 : 1 },
          uFlat: { value: pass === "solid" ? 0 : 1 },
          uFlow: { value: null },
          uLinks: { value: 1 },
        },
        vertexShader: SOLID_VERTEX,
        fragmentShader: SOLID_FRAGMENT,
        transparent: true,
        depthWrite: pass === "solid",
        side: pass === "rim" ? BackSide : FrontSide,
      });
      const mesh = still(new Mesh(geometry, material));
      mesh.renderOrder = order;
      return mesh;
    });
    shape.dispose();
  }
  start(): void {
    this.count = 0;
  }
  /** A copy with its middle at `at`, pointing along `way`, `wide` mm in radius, grown to `grown`. */
  put(at: Vector3, way: Vector3, wide: number, grown: number): void {
    if (this.count >= this.room) return;
    at.toArray(this.at.array, this.count * 3);
    way.toArray(this.way.array, this.count * 3);
    this.size.setXY(this.count, wide, grown);
    this.count += 1;
  }
  end(): void {
    this.geometry.instanceCount = this.count;
    for (const mesh of this.meshes) mesh.visible = this.count > 0;
    if (this.count > 0) for (const attribute of [this.at, this.way, this.size]) attribute.needsUpdate = true;
  }
  dispose(): void {
    this.geometry.dispose();
    for (const { material } of this.meshes) material.dispose();
  }
}

/** A sheet over the whole picture in the stage's colour. What draws after it stays bright, and
 * the board under it is a little quieter. */
export function veilOf(colour: string, dims: number): Mesh<BufferGeometry, ShaderMaterial> {
  const mesh = still(
    new Mesh(
      new PlaneGeometry(2, 2),
      new ShaderMaterial({
        uniforms: { uColour: { value: new Color(colour) }, uDims: { value: dims } },
        vertexShader: "void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }",
        fragmentShader: "uniform vec3 uColour; uniform float uDims; void main() { gl_FragColor = vec4(uColour, uDims);\n#include <colorspace_fragment>\n}",
        transparent: true,
        depthTest: false,
        depthWrite: false,
      }),
    ),
  );
  mesh.renderOrder = ORDER.veil;
  mesh.visible = dims > 0;
  return mesh;
}
