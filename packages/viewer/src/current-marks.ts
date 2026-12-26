// What the current is drawn with: a light along every link, and small solids that ride along it.

import {
  BackSide,
  BufferGeometry,
  Color,
  ConeGeometry,
  DataTexture,
  DoubleSide,
  DynamicDrawUsage,
  Float32BufferAttribute,
  FloatType,
  FrontSide,
  InstancedBufferAttribute,
  InstancedBufferGeometry,
  Mesh,
  RGBAFormat,
  ShaderMaterial,
  SphereGeometry,
  Vector3,
} from "three";
import type { Course } from "./current-course";
import type { Glow } from "./current-flow";
import { LIGHT_FRAGMENT, LIGHT_VERTEX, SOLID_FRAGMENT, SOLID_VERTEX } from "./current-shaders";
import type { Link, Vec3 } from "./protocol";

const ARROW = "#ffd02e";
const GLOW = "#ffc61c";
/** The line on a breadboard's white face, or in a wire's black end. */
const STRIP = "#d58900";
const RIM = "#14161b";
/** What has no known current. */
const UNKNOWN = "#aab3c1";

/** How much of a wire's line its black end holds, in mm, as `wire-mesh.tsx` draws it. */
const HELD_MM = 11.5;
/** One texel per link, as `current-shaders.ts` reads them. */
export class FlowTexture {
  readonly texture: DataTexture;
  private readonly data: Float32Array;
  constructor(readonly links: number) {
    this.data = new Float32Array(Math.max(1, links) * 4);
    this.texture = new DataTexture(this.data, Math.max(1, links), 1, RGBAFormat, FloatType);
  }
  set(link: number, strong: number, shown: number): void {
    this.data[link * 4] = strong;
    this.data[link * 4 + 1] = shown;
  }
  sent(): void {
    this.texture.needsUpdate = true;
  }
}

/** A ribbon along each link's line, all in one geometry. Its shader turns it to the eye. */
export function ribbonsOf(course: Course, links: readonly Link[]): BufferGeometry {
  const data = { position: [] as number[], aWay: [] as number[], aSide: [] as number[], aLink: [] as number[], aKind: [] as number[], aHeld: [] as number[] };
  const index: number[] = [];
  const [way, next] = [new Vector3(), new Vector3()];
  for (const [k, { points, at, length }] of course.lines.entries()) {
    if (points.length < 2) continue;
    const kind = links[k]?.kind === "wire" ? 2 : links[k]?.kind === "strip" ? 1 : 0;
    const last = points.length - 1;
    const point = (n: number) => points[Math.min(last, Math.max(0, n))] as Vec3;
    // Each end is there twice, the second time past the line's end, which is round.
    for (const [n, past] of [[0, -1], ...points.map((_, n) => [n, 0]), [last, 1]] as [number, number][]) {
      way.set(...point(n + 1)).sub(next.set(...point(n - 1))).normalize();
      const run = at[n] as number;
      const held = kind === 2 && Math.min(run, length - run) > HELD_MM ? 0 : 1;
      if (past !== -1) {
        const now = data.aLink.length;
        index.push(now - 2, now - 1, now, now - 1, now + 1, now);
      }
      for (const side of [-1, 1]) {
        data.position.push(...point(n));
        data.aWay.push(...way);
        data.aSide.push(side, past);
        data.aLink.push(k);
        data.aKind.push(kind);
        data.aHeld.push(held);
      }
    }
  }
  const geometry = new BufferGeometry();
  for (const [name, values] of Object.entries(data)) geometry.setAttribute(name, new Float32BufferAttribute(values, name === "position" || name === "aWay" ? 3 : name === "aSide" ? 2 : 1));
  geometry.setIndex(index);
  return geometry;
}

/** The order things draw in after the board: what lies under a surface, the light, the arrows. */
const ORDER = { trace: 30, light: 31, solid: 33 };

const still = (mesh: Mesh) => {
  mesh.frustumCulled = false;
  mesh.raycast = () => {};
  return mesh as Mesh<BufferGeometry, ShaderMaterial>;
};

/** Each strength: how far a middling current's light reaches beside its wire, in mm and at least in
 * CSS px, and how bright it is. */
const LIGHT: Readonly<Record<Exclude<Glow, "none">, { readonly beside: readonly [mm: number, px: number]; readonly show: number }>> = {
  faint: { beside: [0.45, 1.5], show: 0.6 },
  middle: { beside: [0.8, 2.6], show: 0.85 },
  strong: { beside: [1.15, 3.8], show: 1 },
};

/** The light of one strength over the shared geometry, and the faint line under a surface. */
export function lightPasses(geometry: BufferGeometry, flow: FlowTexture, glow: Glow): Mesh<BufferGeometry, ShaderMaterial>[] {
  return ([0, 1] as const).slice(0, glow === "none" ? 1 : 2).map((pass) => {
    const { beside, show } = LIGHT[glow === "none" ? "faint" : glow];
    const material = new ShaderMaterial({
      defines: { PASS: pass },
      uniforms: {
        uFlow: { value: flow.texture },
        uLinks: { value: Math.max(1, flow.links) },
        uHigh: { value: 1 },
        uDense: { value: 1 },
        uBeside: { value: beside },
        uInk: { value: new Color(STRIP) },
        uGlow: { value: new Color(GLOW) },
        uShow: { value: show },
      },
      vertexShader: LIGHT_VERTEX,
      fragmentShader: LIGHT_FRAGMENT,
      transparent: true,
      depthWrite: false,
      side: DoubleSide,
    });
    const mesh = still(new Mesh(geometry, material));
    mesh.renderOrder = pass === 0 ? ORDER.trace : ORDER.light;
    return mesh;
  });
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
          uDense: { value: 1 },
          uLeast: { value: arrow ? 2.9 : 2 },
          uMore: { value: pass === "rim" ? 1.1 : 0 },
          uReach: { value: pass === "trace" ? 3 : 0 },
          uInk: { value: new Color(pass === "rim" ? RIM : arrow ? ARROW : UNKNOWN) },
          uShow: { value: pass === "trace" ? 0.4 : 1 },
          uFlat: { value: pass === "solid" ? 0 : 1 },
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
