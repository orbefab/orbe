// What the current is drawn with: a quiet light along every link, and small arrows that ride along
// it. Both lie in the scene, so what stands in front covers them. Each has a dark edge, so it reads
// on a white breadboard and on a yellow wire as it does on a black part, and in grey.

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
import type { CurrentLink, Vec3 } from "./protocol";
import { WIRE_RADIUS_MM } from "./wire-mesh";

/** A lemon light, so nobody takes it for a warning's amber. */
const LIGHT = "#fff04a";
const EDGE = "#191a10";
/** What has no known current. */
const UNKNOWN = "#aab3c1";
/** How much of a wire's line its black end holds, in mm, as `wire-mesh.tsx` draws it. */
const HELD_MM = 11.5;
/** How far a middling current's light reaches beside its wire, in mm and at least in CSS px. From far
 * away it stays within so many mm, or the light of a whole board would run together. */
const BESIDE = { mm: 0.75, px: 2.4, most: 1.1 };

const COMMON = `
uniform float uHigh;
/** Pixels of the picture in one CSS px. */
uniform float uDense;
/** CSS px in a millimetre at a point the camera sees. The top view draws with no perspective. */
bool deep() { return projectionMatrix[2][3] != 0.0; }
float pxPerMm(vec3 at) { return projectionMatrix[1][1] * uHigh * 0.5 / uDense / (deep() ? max(-at.z, 1.0) : 1.0); }
vec3 eyeFrom(vec3 at) { return deep() ? normalize(-at) : vec3(0.0, 0.0, 1.0); }
/** Where \`at\` lands, with the depth of a point \`nearer\` mm closer to the eye. So a line that
 * lies this far under a surface still shows, and one further behind does not. */
vec4 placed(vec3 at, float nearer) {
  vec4 here = projectionMatrix * vec4(at, 1.0);
  vec4 near_ = projectionMatrix * vec4(at + eyeFrom(at) * nearer, 1.0);
  here.z = near_.z / near_.w * here.w;
  return here;
}`;

/** A ribbon along the link's line that turns to the eye. PASS is 0 for the faint trace under a
 * surface, such as in a wire's black end, and 1 for the light. A wire covers the middle of its light,
 * so it keeps its colour and wears the light on its two edges. A strip or a leg is a thin line. */
const LIGHT_VERTEX = `
attribute vec3 aAt;
attribute vec3 aWay;
/** Which side of the line, and which way past its end, each -1, 0 or 1. */
attribute vec2 aSide;
attribute float aLink;
/** 0 for a leg, 1 for a strip and 2 for a wire. */
attribute float aKind;
attribute float aHeld;
/** How strong each link's current is and how much of its light shows, each from 0 to 1. */
uniform sampler2D uFlow;
uniform float uLinks;
varying vec2 vSide;
varying float vCore;
varying float vShow;
varying float vWire;
${COMMON}
void main() {
  vec2 flow = texture2D(uFlow, vec2((aLink + 0.5) / uLinks, 0.5)).xy;
  vWire = aKind == 2.0 ? 1.0 : 0.0;
#if PASS == 0
  vShow = flow.y * aHeld;
#else
  vShow = flow.y * (1.0 - aHeld * vWire);
#endif
  if (vShow < 0.02) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  vec3 middle = (modelViewMatrix * vec4(aAt, 1.0)).xyz;
  float px = pxPerMm(middle);
  float more = flow.x * flow.x;
  float core = max(0.2 + 0.2 * more, (0.55 + 0.35 * flow.x) / px);
#if PASS == 0
  float radius = core;
#else
  core = mix(core, ${WIRE_RADIUS_MM.toFixed(2)}, vWire);
  float beside = max(${BESIDE.mm.toFixed(2)} * (0.45 + 1.3 * more), min(${BESIDE.px.toFixed(2)} * (0.45 + flow.x) / px, ${BESIDE.most.toFixed(2)}));
  float radius = core + beside * (aKind == 0.0 ? 0.6 : 1.0);
#endif
  vCore = core / radius;
  vSide = aSide;
  vec3 way = (modelViewMatrix * vec4(aWay, 0.0)).xyz;
  vec3 side = cross(way, eyeFrom(middle));
  side = length(side) < 0.001 ? vec3(1.0, 0.0, 0.0) : normalize(side);
  vec3 at = middle + (side * aSide.x + way * aSide.y) * radius;
#if PASS == 0
  gl_Position = placed(at, mix(3.0, 2.0, vWire) + 0.15);
#else
  // As deep as the middle of its line, so the wire covers the light behind it, and so does the
  // wire beside it.
  gl_Position = placed(at, 0.0);
  vec4 flat_ = placed(middle, 0.9 - 0.9 * vWire);
  gl_Position.z = flat_.z / flat_.w * gl_Position.w;
#endif
}`;

const LIGHT_FRAGMENT = `
varying vec2 vSide;
varying float vCore;
varying float vShow;
varying float vWire;
uniform vec3 uLight;
uniform vec3 uEdge;
void main() {
  float out_ = length(vSide);
  if (out_ > 1.0) discard;
#if PASS == 0
  gl_FragColor = vec4(uLight, vShow * 0.42);
#else
  // From the edge of the core, at 0, to the end of the light, at 1.
  float beside = clamp((out_ - vCore) / max(1.0 - vCore, 0.001), 0.0, 1.0);
  float light = (1.0 - smoothstep(0.1, 0.8, beside)) * mix(0.9, 0.78, vWire);
  float edge = (1.0 - smoothstep(0.5, 1.0, beside)) * 0.5;
  float show = light + edge * (1.0 - light);
  gl_FragColor = vec4(mix(uEdge, uLight, light / max(show, 0.001)), show * vShow);
#endif
  #include <colorspace_fragment>
}`;

/** Small solids along the line, a cone or a ball each, sized in mm and never too small to see. */
const SOLID_VERTEX = `
attribute vec3 aShape;
attribute vec3 aAt;
attribute vec3 aWay;
attribute float aSize;
attribute float aGrown;
uniform float uLeast;
uniform float uMore;
uniform float uReach;
varying vec3 vNormal_;
${COMMON}
void main() {
  vec3 middle = (modelViewMatrix * vec4(aAt, 1.0)).xyz;
  float px = pxPerMm(middle);
  float size = aSize * clamp(uLeast / px, 1.0, 1.7) * aGrown;
  vec3 up = abs(aWay.y) > 0.9 ? vec3(1.0, 0.0, 0.0) : vec3(0.0, 1.0, 0.0);
  vec3 one = normalize(cross(up, aWay));
  vec3 two = cross(one, aWay);
  vec3 out_ = one * normal.x + aWay * normal.y + two * normal.z;
  vec3 at = (one * aShape.x + aWay * aShape.y + two * aShape.z) * size + out_ * uMore / px;
  vNormal_ = normalize((modelViewMatrix * vec4(out_, 0.0)).xyz);
  gl_Position = placed(middle + (modelViewMatrix * vec4(at, 0.0)).xyz, uReach + 0.15);
}`;

const SOLID_FRAGMENT = `
varying vec3 vNormal_;
uniform vec3 uInk;
uniform float uShow;
uniform float uFlat;
void main() {
  float light = mix(0.74 + 0.3 * max(dot(normalize(vNormal_), normalize(vec3(0.25, 0.8, 0.55))), 0.0), 1.0, uFlat);
  gl_FragColor = vec4(uInk * light, uShow);
  #include <colorspace_fragment>
}`;

/** One pass over `geometry`. Nothing picks it, and it is never culled. No geometry here has a
 * `position`, so the picture's own passes for depth and outlines draw nothing of it. */
function pass(geometry: BufferGeometry, order: number, material: ShaderMaterial): Mesh<BufferGeometry, ShaderMaterial> {
  Object.assign(material, { transparent: true, toneMapped: false });
  Object.assign(material.uniforms, { uHigh: { value: 1 }, uDense: { value: 1 } });
  const mesh = new Mesh(geometry, material);
  mesh.frustumCulled = false;
  mesh.raycast = () => {};
  mesh.renderOrder = order;
  return mesh;
}

/** The light along each link's line, in one geometry for them all. */
export class Light {
  readonly meshes: readonly Mesh<BufferGeometry, ShaderMaterial>[];
  private readonly geometry = new BufferGeometry();
  private readonly data: Float32Array;
  private readonly texture: DataTexture;

  constructor({ lines }: Course, links: readonly CurrentLink[]) {
    const many = Math.max(1, links.length);
    this.data = new Float32Array(many * 4);
    this.texture = new DataTexture(this.data, many, 1, RGBAFormat, FloatType);
    const data = { aAt: [] as number[], aWay: [] as number[], aSide: [] as number[], aLink: [] as number[], aKind: [] as number[], aHeld: [] as number[] };
    const index: number[] = [];
    const [way, back] = [new Vector3(), new Vector3()];
    for (const [k, { points, at, length }] of lines.entries()) {
      if (points.length < 2) continue;
      const kind = links[k]?.kind === "wire" ? 2 : links[k]?.kind === "strip" ? 1 : 0;
      const last = points.length - 1;
      const point = (n: number) => points[Math.min(last, Math.max(0, n))] as Vec3;
      // Each end is there twice, the second time past the line's end, which is round.
      for (const [n, past] of [[0, -1], ...points.map((_, n) => [n, 0]), [last, 1]] as [number, number][]) {
        way.set(...point(n + 1)).sub(back.set(...point(n - 1))).normalize();
        const run = at[n] as number;
        const now = data.aLink.length;
        if (past !== -1) index.push(now - 2, now - 1, now, now - 1, now + 1, now);
        for (const side of [-1, 1]) {
          data.aAt.push(...point(n));
          data.aWay.push(...way);
          data.aSide.push(side, past);
          data.aLink.push(k);
          data.aKind.push(kind);
          data.aHeld.push(kind === 2 && Math.min(run, length - run) > HELD_MM ? 0 : 1);
        }
      }
    }
    const { geometry } = this;
    for (const [name, values] of Object.entries(data)) geometry.setAttribute(name, new Float32BufferAttribute(values, values.length / Math.max(1, data.aLink.length)));
    geometry.setIndex(index);
    this.meshes = [0, 1].map((nth) => {
      const uniforms = { uFlow: { value: this.texture }, uLinks: { value: many }, uLight: { value: new Color(LIGHT) }, uEdge: { value: new Color(EDGE) } };
      return pass(geometry, 30 + nth, new ShaderMaterial({ defines: { PASS: nth }, uniforms, vertexShader: LIGHT_VERTEX, fragmentShader: LIGHT_FRAGMENT, depthWrite: false, side: DoubleSide }));
    });
  }
  set(link: number, strong: number, shown: number): void {
    this.data[link * 4] = strong;
    this.data[link * 4 + 1] = shown;
  }
  end(): void {
    this.texture.needsUpdate = true;
  }
  dispose(): void {
    this.texture.dispose();
    this.geometry.dispose();
    for (const { material } of this.meshes) material.dispose();
  }
}

/** Many copies of one small solid with a dark edge, and a faint trace of each that lies just under
 * a surface. */
export class Solids {
  readonly meshes: readonly Mesh<BufferGeometry, ShaderMaterial>[];
  private readonly geometry = new InstancedBufferGeometry();
  private readonly each: Readonly<Record<"aAt" | "aWay" | "aSize" | "aGrown", InstancedBufferAttribute>>;
  private count = 0;

  constructor(kind: "arrow" | "dot", private readonly room: number) {
    const arrow = kind === "arrow";
    // A radius of 1. An arrow points up its own Y.
    const shape = arrow ? new ConeGeometry(1, 2.5, 14) : new SphereGeometry(1, 12, 8);
    const { geometry } = this;
    geometry.setIndex(shape.getIndex());
    geometry.setAttribute("aShape", shape.getAttribute("position"));
    geometry.setAttribute("normal", shape.getAttribute("normal"));
    const of = (size: number) => new InstancedBufferAttribute(new Float32Array(Math.max(1, room) * size), size).setUsage(DynamicDrawUsage) as InstancedBufferAttribute;
    this.each = { aAt: of(3), aWay: of(3), aSize: of(1), aGrown: of(1) };
    for (const [name, attribute] of Object.entries(this.each)) geometry.setAttribute(name, attribute);
    const made = (order: number, ink: string, { more = 0, reach = 0, show = 1 }, lit: boolean) => {
      const uniforms = { uLeast: { value: arrow ? 2.9 : 2 }, uMore: { value: more }, uReach: { value: reach }, uInk: { value: new Color(ink) }, uShow: { value: show }, uFlat: { value: lit ? 0 : 1 } };
      return pass(geometry, order, new ShaderMaterial({ uniforms, vertexShader: SOLID_VERTEX, fragmentShader: SOLID_FRAGMENT, depthWrite: lit, side: more > 0 ? BackSide : FrontSide }));
    };
    const ink = arrow ? LIGHT : UNKNOWN;
    this.meshes = [made(30, ink, { reach: 3, show: 0.4 }, false), made(33, ink, {}, true), made(34, EDGE, { more: 1.1 }, false)];
  }
  start(): void {
    this.count = 0;
  }
  /** A copy with its middle at `at`, pointing along `way`, `wide` mm in radius, grown to `grown`. */
  put(at: Vector3, way: Vector3, wide: number, grown: number): void {
    if (this.count >= this.room) return;
    const { aAt, aWay, aSize, aGrown } = this.each;
    aAt.setXYZ(this.count, at.x, at.y, at.z);
    aWay.setXYZ(this.count, way.x, way.y, way.z);
    aSize.setX(this.count, wide);
    aGrown.setX(this.count, grown);
    this.count += 1;
  }
  end(): void {
    this.geometry.instanceCount = this.count;
    for (const mesh of this.meshes) mesh.visible = this.count > 0;
    if (this.count > 0) for (const attribute of Object.values(this.each)) attribute.needsUpdate = true;
  }
  dispose(): void {
    this.geometry.dispose();
    for (const { material } of this.meshes) material.dispose();
  }
}
