// The scene's heights seen from straight above, blurred twice, and the light its lit LEDs drop.
// Every surface reads them to know how much of the sky the things around it hide, so parts sit on
// their board and a board on its desk. It is drawn again only when something moved, and it costs
// each surface two lookups, so it holds without a graphics chip where shading the screen would not.
import {
  CustomBlending,
  OneFactor,
  Box3,
  BufferAttribute,
  BufferGeometry,
  Color,
  HalfFloatType,
  LinearFilter,
  Matrix4,
  Mesh,
  type MeshStandardMaterial,
  type Object3D,
  OrthographicCamera,
  PlaneGeometry,
  Points,
  Scene,
  ShaderMaterial,
  type Texture,
  Vector2,
  Vector3,
  Vector4,
  WebGLRenderTarget,
  type WebGLRenderer,
} from "three";
import type { Box } from "./camera-frame";
import type { DrawnScene } from "./draw";

export const RELIEF_LAYER = 14;
const MARGIN_MM = 30;
const FINE_PX = 512;
const COARSE_PX = 128;
export const FINE_MM = 1.6;
export const COARSE_MM = 9;

const FULL = `varying vec2 vAt; void main() { vAt = position.xy * 0.5 + 0.5; gl_Position = vec4(position.xy, 0.0, 1.0); }`;

export interface ReliefUniforms {
  readonly [name: string]: { value: unknown };
  readonly uFine: { value: Texture | null };
  readonly uCoarse: { value: Texture | null };
  readonly uGlow: { value: Texture | null };
  /** The least x and z the relief covers, and one over its size. */
  readonly uReliefBox: { value: Vector4 };
  /** The height that reads 0, and one over the mm that read 1. */
  readonly uReliefRise: { value: Vector2 };
  /** How much of the shade shows, 0 to 1. */
  readonly uReliefBy: { value: number };
}

export class Relief {
  readonly uniforms: ReliefUniforms = {
    uFine: { value: null },
    uCoarse: { value: null },
    uGlow: { value: null },
    uReliefBox: { value: new Vector4(0, 0, 1, 1) },
    uReliefRise: { value: new Vector2(0, 1) },
    uReliefBy: { value: 1 },
  };
  private below = false;
  private covered: { readonly box: Box; readonly floor: number } | null = null;
  private readonly camera = new OrthographicCamera();
  private readonly raw: WebGLRenderTarget;
  private readonly fine: readonly [WebGLRenderTarget, WebGLRenderTarget];
  private readonly coarse = [target(COARSE_PX), target(COARSE_PX)] as const;
  private readonly glow = target(COARSE_PX);
  private readonly quad = new Scene();
  private readonly heights: ShaderMaterial;
  private readonly blur: ShaderMaterial;
  private readonly lights = new Scene();
  private readonly points: Points<BufferGeometry, ShaderMaterial>;
  private spanMm = 1;
  private said = Number.NaN;
  private lit = "";

  /** What stands or moves beside the scene's own parts, such as the hand that holds the build. */
  also: readonly Object3D[] = [];

  /** `px` is the size of the finest image. Half of it looks nearly the same, and a computer without a
   * graphics chip draws it again four times as fast when something moves. */
  constructor(px = FINE_PX) {
    this.raw = target(px, true);
    this.fine = [target(px), target(px)];
    this.camera.layers.set(RELIEF_LAYER);
    this.heights = new ShaderMaterial({
      uniforms: { uReliefRise: this.uniforms.uReliefRise },
      vertexShader: `varying float vY; void main() {
        vec4 at = vec4(position, 1.0);
        #ifdef USE_INSTANCING
          at = instanceMatrix * at;
        #endif
        at = modelMatrix * at; vY = at.y; gl_Position = projectionMatrix * viewMatrix * at; }`,
      fragmentShader: `uniform vec2 uReliefRise; varying float vY; void main() { float h = (vY - uReliefRise.x) * uReliefRise.y; gl_FragColor = vec4(h, h * h, 0.0, 1.0); }`,
      side: 2,
    });
    this.blur = new ShaderMaterial({
      uniforms: { uFrom: { value: null }, uStep: { value: new Vector2() } },
      vertexShader: FULL,
      fragmentShader: `uniform sampler2D uFrom; uniform vec2 uStep; varying vec2 vAt; void main() {
        vec4 sum = vec4(0.0); float all = 0.0;
        for (int k = -6; k <= 6; k++) { float d = float(k) / 3.0; float w = exp(-0.5 * d * d); sum += w * texture2D(uFrom, vAt + uStep * d); all += w; }
        gl_FragColor = sum / all; }`,
      depthTest: false,
      depthWrite: false,
    });
    const quad = new Mesh(new PlaneGeometry(2, 2), this.blur);
    quad.frustumCulled = false;
    this.quad.add(quad);
    this.points = new Points(
      new BufferGeometry(),
      new ShaderMaterial({
        uniforms: { uReliefBox: this.uniforms.uReliefBox, uReliefRise: this.uniforms.uReliefRise, uPx: { value: COARSE_PX } },
        vertexShader: `attribute vec4 lamp; uniform vec4 uReliefBox; uniform float uPx; varying vec3 vLamp; varying float vHigh; varying float vReach; varying float vRise; uniform vec2 uReliefRise;
          void main() { vRise = (position.y - uReliefRise.x) * uReliefRise.y; vLamp = lamp.rgb; vHigh = lamp.a; vReach = lamp.a * 7.0; gl_Position = vec4((position.xz - uReliefBox.xy) * uReliefBox.zw * 2.0 - 1.0, 0.0, 1.0); gl_PointSize = 2.0 * vReach * uReliefBox.z * uPx; }`,
        fragmentShader: `varying vec3 vLamp; varying float vHigh; varying float vReach; varying float vRise; void main() {
          float d = length(gl_PointCoord - 0.5) * 2.0 * vReach; float q = d / vHigh;
          vec3 light = vLamp * pow(1.0 + q * q, -1.5) * smoothstep(vReach, vReach * 0.6, d);
          gl_FragColor = vec4(light, dot(light, vec3(1.0)) * vRise); }`,
        // The alpha sums each lamp's height by its light, so a reader knows how high the light hangs.
        blending: CustomBlending,
        blendSrc: OneFactor,
        blendDst: OneFactor,
        depthTest: false,
        depthWrite: false,
        transparent: true,
      })
    );
    this.points.frustumCulled = false;
    this.lights.add(this.points);
  }

  /** Reads the heights from the side the camera is on: from above, or `below` the table, where what
   * hangs lowest hides the sky from what is over it. */
  seenFrom(below: boolean): void {
    if (this.below === below) return;
    this.below = below;
    if (this.covered !== null) this.cover(this.covered.box, this.covered.floor);
  }

  /** Covers `box`, the whole scene in the viewer's world, with the floor at `floor`. */
  cover(box: Box, floor: number): void {
    const wide = Math.max(box.max[0] - box.min[0], box.max[2] - box.min[2]) + 2 * MARGIN_MM;
    const [x, z] = [(box.min[0] + box.max[0]) / 2, (box.min[2] + box.max[2]) / 2];
    this.spanMm = wide;
    this.covered = { box, floor };
    const up = this.below ? -1 : 1;
    Object.assign(this.camera, { left: -wide / 2, right: wide / 2, top: (-up * wide) / 2, bottom: (up * wide) / 2, near: 1, far: 1000 });
    this.camera.position.set(x, up * 500, z);
    this.camera.up.set(0, 0, -up);
    this.camera.lookAt(x, 0, z);
    this.camera.updateProjectionMatrix();
    this.camera.updateMatrixWorld();
    this.uniforms.uReliefBox.value.set(x - wide / 2, z - wide / 2, 1 / wide, 1 / wide);
    this.uniforms.uReliefRise.value.set(this.below ? box.max[1] + 0.5 : floor, up / Math.max(box.max[1] - floor, 10));
    this.said = Number.NaN;
    this.lit = "";
  }

  /** Something took another shape where it stands. */
  changed(): void {
    this.said = Number.NaN;
  }

  /** Draws the heights again when a node of `built` moved, and says whether it did. */
  update(gl: WebGLRenderer, scene: Scene, built: DrawnScene): boolean {
    this.shine(gl, built);
    const now = stance(built, this.also);
    if (now === this.said && this.uniforms.uFine.value !== null) return false;
    this.said = now;
    scene.updateMatrixWorld();
    const kept = { background: scene.background, over: scene.overrideMaterial, auto: gl.shadowMap.autoUpdate, needs: gl.shadowMap.needsUpdate, colour: gl.getClearColor(new Color()), alpha: gl.getClearAlpha(), target: gl.getRenderTarget(), clear: gl.autoClear };
    scene.background = null;
    scene.overrideMaterial = this.heights;
    gl.shadowMap.autoUpdate = false;
    gl.shadowMap.needsUpdate = false;
    gl.autoClear = true;
    gl.setClearColor(0x000000, 1);
    gl.setRenderTarget(this.raw);
    gl.render(scene, this.camera);
    scene.overrideMaterial = kept.over;
    scene.background = kept.background;
    const soften = (from: WebGLRenderTarget, by: readonly [WebGLRenderTarget, WebGLRenderTarget], mm: number) => {
      for (const [k, source] of [from, by[0]].entries()) {
        this.blur.uniforms.uFrom!.value = source.texture;
        (this.blur.uniforms.uStep!.value as Vector2).set(k === 0 ? mm / this.spanMm : 0, k === 1 ? mm / this.spanMm : 0);
        gl.setRenderTarget(by[k] as WebGLRenderTarget);
        gl.render(this.quad, this.camera);
      }
    };
    const quadOn = (this.quad.children[0] as Mesh).layers;
    quadOn.enable(RELIEF_LAYER);
    soften(this.raw, this.fine, FINE_MM * 0.6);
    soften(this.fine[1], this.coarse, COARSE_MM * 0.6);
    gl.setRenderTarget(kept.target);
    gl.setClearColor(kept.colour, kept.alpha);
    gl.shadowMap.autoUpdate = kept.auto;
    gl.shadowMap.needsUpdate = kept.needs;
    gl.autoClear = kept.clear;
    this.uniforms.uFine.value = this.fine[1].texture;
    this.uniforms.uCoarse.value = this.coarse[1].texture;
    return true;
  }

  /** Drops each lit LED's light on what lies around it. */
  private shine(gl: WebGLRenderer, built: DrawnScene): void {
    const lamps: { at: Vector3; high: number; material: MeshStandardMaterial }[] = [];
    let now = "";
    for (const { material } of built.glows) if (material.emissiveIntensity > 0.02) now += `${material.uuid}:${material.emissive.getHex()}:${material.emissiveIntensity.toFixed(2)};`;
    if (now === this.lit && this.uniforms.uGlow.value !== null) return;
    this.lit = now;
    const lit = new Set(built.glows.filter((glow) => glow.material.emissiveIntensity > 0.02).map((glow) => glow.material));
    built.root.traverse((object) => {
      if (!(object instanceof Mesh) || !lit.has(object.material)) return;
      const box = new Box3().copy(object.geometry.boundingBox ?? (object.geometry.computeBoundingBox(), object.geometry.boundingBox)).applyMatrix4(object.matrixWorld as Matrix4);
      const at = box.getCenter(new Vector3());
      lamps.push({ at, high: Math.max((box.max.y - box.min.y) * 0.9, 1.4), material: object.material });
    });
    const at = new Float32Array(lamps.length * 3);
    const lamp = new Float32Array(lamps.length * 4);
    for (const [k, each] of lamps.entries()) {
      each.at.toArray(at, 3 * k);
      const { emissive, emissiveIntensity } = each.material;
      const by = Math.min(emissiveIntensity, 1.5) * 0.55;
      lamp.set([emissive.r * by, emissive.g * by, emissive.b * by, each.high], 4 * k);
    }
    this.points.geometry.dispose();
    this.points.geometry = new BufferGeometry();
    this.points.geometry.setAttribute("position", new BufferAttribute(at, 3));
    this.points.geometry.setAttribute("lamp", new BufferAttribute(lamp, 4));
    this.points.visible = lamps.length > 0;
    this.points.layers.enable(RELIEF_LAYER);
    const kept = { colour: gl.getClearColor(new Color()), alpha: gl.getClearAlpha(), target: gl.getRenderTarget(), clear: gl.autoClear, auto: gl.shadowMap.autoUpdate };
    gl.shadowMap.autoUpdate = false;
    gl.autoClear = true;
    gl.setClearColor(0x000000, 0);
    gl.setRenderTarget(this.glow);
    gl.render(this.lights, this.camera);
    gl.setRenderTarget(kept.target);
    gl.setClearColor(kept.colour, kept.alpha);
    gl.autoClear = kept.clear;
    gl.shadowMap.autoUpdate = kept.auto;
    this.uniforms.uGlow.value = this.glow.texture;
  }

  dispose(): void {
    for (const each of [this.raw, ...this.fine, ...this.coarse, this.glow]) each.dispose();
    for (const each of [this.heights, this.blur, this.points.material]) each.dispose();
  }
}

/** One number for where every part and every joint of `built` stands, which changes when any moves. */
function stance(built: DrawnScene, also: readonly Object3D[]): number {
  let sum = 0;
  let place = 1;
  const add = ({ position: p, quaternion: q }: Object3D) => {
    for (const value of [p.x, p.y, p.z, q.x * 90, q.y * 90, q.z * 90]) {
      place = (place * 1.6180339887) % 97;
      sum += Math.round(value * 100) * place;
    }
  };
  for (const each of also) add(each);
  for (const part of built.root.children) add(part);
  for (const { node } of built.turns) add(node);
  for (const { node } of built.slides) add(node);
  return sum;
}

function target(px: number, depth = false): WebGLRenderTarget {
  return new WebGLRenderTarget(px, px, { type: HalfFloatType, minFilter: LinearFilter, magFilter: LinearFilter, depthBuffer: depth, generateMipmaps: false });
}

/** GLSL that reads the relief: `lookShade(world, normal)` is the share of the sky a point keeps,
 * and `lookGlow(world)` the light lit LEDs drop on it. */
export const RELIEF_GLSL = `
  uniform sampler2D uFine; uniform sampler2D uCoarse; uniform sampler2D uGlow; uniform vec4 uReliefBox; uniform vec2 uReliefRise; uniform float uReliefBy;
  float lookHidden(sampler2D from, vec2 at, float y, float reach) {
    vec2 m = texture2D(from, at).rg;
    float s = sqrt(max(m.y - m.x * m.x, 1e-6));
    float z = (m.x - y) / s;
    float over = s * 0.3989 * exp(-0.5 * z * z) + (m.x - y) / (1.0 + exp(-1.7 * z));
    return over / (over + reach);
  }
  float lookShade(vec3 world, vec3 n) {
    float y = (world.y - uReliefRise.x) * uReliefRise.y;
    vec2 at = world.xz - uReliefBox.xy;
    float near = lookHidden(uFine, (at + n.xz * ${(FINE_MM * 0.8).toFixed(2)}) * uReliefBox.zw, y, ${(FINE_MM * 0.9).toFixed(2)} * abs(uReliefRise.y));
    float far = lookHidden(uCoarse, (at + n.xz * ${(COARSE_MM * 0.5).toFixed(2)}) * uReliefBox.zw, y, ${(COARSE_MM * 0.9).toFixed(2)} * abs(uReliefRise.y));
    return mix(1.0, (1.0 - 0.75 * near) * (1.0 - 0.7 * far), uReliefBy);
  }
  vec3 lookGlow(vec3 world) {
    vec4 light = texture2D(uGlow, (world.xz - uReliefBox.xy) * uReliefBox.zw);
    float lamp = light.a / max(dot(light.rgb, vec3(1.0)), 1e-5);
    float over = ((world.y - uReliefRise.x) * uReliefRise.y - lamp) / abs(uReliefRise.y);
    return light.rgb * (1.0 - smoothstep(1.5, 5.0, over));
  }
`;
