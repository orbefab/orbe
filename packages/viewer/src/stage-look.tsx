// The room, the light and the floor of each look.
import { useFrame, useThree } from "@react-three/fiber";
import { BlendFunction, Effect } from "postprocessing";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  BackSide,
  Color,
  DataTexture,
  type DirectionalLight,
  LinearFilter,
  LinearMipmapLinearFilter,
  Mesh,
  MeshBasicMaterial,
  PCFShadowMap,
  PlaneGeometry,
  PMREMGenerator,
  RepeatWrapping,
  Scene,
  ShaderMaterial,
  ShadowMaterial,
  SphereGeometry,
  type Texture,
  Vector2,
  Vector3,
  Vector4,
  type WebGLRenderer,
} from "three";
import { type Box, union } from "./camera-frame";
import type { DrawnScene } from "./draw";
import { shared } from "./dress";
import type { Background, Room } from "./backgrounds";
import { letters, MARK_UNITS, MARK_WIDE, PRINT_GLSL } from "./mat-print";
import type { Look } from "./look";
import { type Relief, RELIEF_GLSL } from "./relief";

/** Hands the room to the shaders that work it out by formula. */
export function setRoom({ up, side, down, lamps }: Room): void {
  shared.uRoomUp.value.set(up);
  shared.uRoomSide.value.set(side);
  shared.uRoomDown.value.set(down);
  for (let k = 0; k < 3; k += 1) {
    const { at: [x, y, z], size: [wide, high], light, colour } = lamps[k] ?? { at: [0, 1, 0], size: [0, 0], light: 0, colour: "#000000" };
    const far = Math.hypot(x, y, z);
    shared.uLampAt.value[k]?.set(x / far, y / far, z / far, (wide * high) / (2 * Math.PI * far * far));
    shared.uLampLight.value[k]?.set(colour).multiplyScalar(light);
  }
}

const rooms = new WeakMap<WebGLRenderer, Map<Room, Texture>>();

/** The room as an image that lights every surface, made once for each renderer. */
export function lookRoom(gl: WebGLRenderer, room: Room): Texture {
  let made = rooms.get(gl);
  if (made === undefined) rooms.set(gl, (made = new Map()));
  const ready = made.get(room);
  if (ready !== undefined) return ready;
  const { up, side, down, lamps } = room;
  const scene = new Scene();
  const walls = new ShaderMaterial({
    side: BackSide,
    uniforms: { up: { value: new Color(up) }, side_: { value: new Color(side) }, down: { value: new Color(down) } },
    vertexShader: "varying vec3 vAt; void main() { vAt = normalize(position); gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: "uniform vec3 up; uniform vec3 side_; uniform vec3 down; varying vec3 vAt; void main() { float h = normalize(vAt).y; gl_FragColor = vec4(h > 0.0 ? mix(side_, up, h) : mix(side_, down, min(1.0, -h * 2.5)), 1.0); }",
  });
  scene.add(new Mesh(new SphereGeometry(20, 24, 16), walls));
  for (const { at, size, light, colour } of lamps) {
    const lamp = new Mesh(new PlaneGeometry(...size), new MeshBasicMaterial({ color: new Color(colour).multiplyScalar(light), side: 2 }));
    lamp.position.set(...at);
    lamp.lookAt(0, 0, 0);
    scene.add(lamp);
  }
  const pmrem = new PMREMGenerator(gl);
  const texture = pmrem.fromScene(scene, 0.02).texture;
  pmrem.dispose();
  scene.traverse((object) => {
    if (!(object instanceof Mesh)) return;
    object.geometry.dispose();
    object.material.dispose();
  });
  made.set(room, texture);
  return texture;
}

/** The one lamp that casts a shadow. The room lights the rest. Its shadow is drawn again only when
 * the relief says something moved. */
export function LookLight({ boxes, look, on, relief, built }: { boxes: readonly Box[]; look: Look; on: Background; relief: Relief; built: DrawnScene }) {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  const lamp = useRef<DirectionalLight>(null);
  const { key } = on;
  // How far each part has gone from where the scene put it. The lamp and the relief follow, so a
  // piece that drives away keeps its shadow.
  const rest = useMemo(() => built.root.children.map((part) => part.position.clone()), [built]);
  const gone = useRef({ low: [0, 0, 0], high: [0, 0, 0] });
  const [reach, setReach] = useState(0);
  useLayoutEffect(() => {
    const light = lamp.current;
    if (light === null) return;
    gl.shadowMap.enabled = true;
    gl.shadowMap.type = PCFShadowMap;
    gl.shadowMap.autoUpdate = false;
    const all = union(boxes);
    const { low, high } = gone.current;
    const box: Box = { min: [all.min[0] + (low[0] ?? 0), all.min[1], all.min[2] + (low[2] ?? 0)], max: [all.max[0] + (high[0] ?? 0), all.max[1] + (high[1] ?? 0), all.max[2] + (high[2] ?? 0)] };
    const [x, y, z] = [(box.min[0] + box.max[0]) / 2, box.min[1], (box.min[2] + box.max[2]) / 2];
    const half = Math.max(Math.hypot(box.max[0] - box.min[0], box.max[2] - box.min[2]) / 2 + 6, 30);
    const long = Math.hypot(...key.from);
    const away = half * 3;
    light.position.set(x + (key.from[0] / long) * away, y + (key.from[1] / long) * away, z + (key.from[2] / long) * away);
    light.target.position.set(x, y, z);
    light.target.updateMatrixWorld();
    shared.uKeyLight.value.set(key.colour).multiplyScalar(key.strength);
    shared.uKeyFrom.value.set(key.from[0] / long, key.from[1] / long, key.from[2] / long);
    const { shadow } = light;
    Object.assign(shadow.camera, { left: -half, right: half, top: half, bottom: -half, near: away * 0.2, far: away * 2 });
    shadow.camera.updateProjectionMatrix();
    const px = look.tier === "full" ? 2048 : 1024;
    if (shadow.mapSize.x !== px) {
      shadow.mapSize.set(px, px);
      shadow.map?.dispose();
      shadow.map = null;
    }
    // The blur is a length on the desk, so a small board and a large one cast the same soft edge.
    shadow.radius = Math.min((key.soft * 0.18 * px) / (2 * half), 9);
    shadow.bias = -0.0006;
    shadow.normalBias = 0.05;
    relief.cover(box, box.min[1] - 0.5);
    gl.shadowMap.needsUpdate = true;
    return () => {
      gl.shadowMap.autoUpdate = true;
    };
  }, [boxes, gl, key, look.tier, reach, relief]);
  useFrame(() => {
    if (!relief.update(gl, scene, built)) return;
    gl.shadowMap.needsUpdate = true;
    const { low, high } = gone.current;
    let grew = false;
    for (const [k, part] of built.root.children.entries()) {
      const from = rest[k];
      if (from === undefined) continue;
      // The part frame's x, y and z are the world's x, -z and y.
      for (const [axis, off] of [part.position.x - from.x, part.position.z - from.z, from.y - part.position.y].entries()) {
        const step = Math.sign(off) * Math.ceil(Math.abs(off) / 20) * 20;
        if (off < (low[axis] ?? 0) - 15) [low[axis], grew] = [step, true];
        if (off > (high[axis] ?? 0) + 15) [high[axis], grew] = [step, true];
      }
    }
    if (grew) setReach((n) => n + 1);
    // After the frame's pose and before the composer draws it.
  }, 0.5);
  return <directionalLight castShadow color={key.colour} intensity={key.strength} ref={lamp} />;
}

let grainMade: DataTexture | undefined;

/** Fine grain for any desk, made once: streaks along x in red, speckle in green and clouds in blue.
 * It wraps at every side. */
function grain(): DataTexture {
  if (grainMade !== undefined) return grainMade;
  const n = 256;
  const data = new Uint8Array(n * n * 4);
  let seed = 7;
  const next = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  const byte = (v: number) => Math.max(0, Math.min(255, v));
  const waves = Array.from({ length: 42 }, () => ({ fy: Math.ceil(next() * 46), fx: Math.floor(next() * 3), at: next() * 6.283, by: next() }));
  const puffs = Array.from({ length: 36 }, () => ({ fx: Math.round(next() * 18 - 9), fy: Math.round(next() * 18 - 9), at: next() * 6.283 }));
  for (let y = 0; y < n; y += 1) {
    for (let x = 0; x < n; x += 1) {
      let v = 0;
      for (const w of waves) v += (w.by * Math.sin(6.283 * ((w.fy * y) / n + (w.fx * x) / n) + w.at + 1.4 * Math.sin((6.283 * x) / n + w.at))) / (1 + w.fy * 0.05);
      let c = 0;
      for (const p of puffs) c += Math.sin(6.283 * ((p.fx * x) / n + (p.fy * y) / n) + p.at) / (1 + 0.3 * Math.hypot(p.fx, p.fy));
      const k = 4 * (y * n + x);
      data[k] = byte(128 + v * 9);
      data[k + 1] = Math.floor(next() * 255);
      data[k + 2] = byte(128 + c * 26);
      data[k + 3] = 255;
    }
  }
  const texture = new DataTexture(data, n, n);
  texture.wrapS = RepeatWrapping;
  texture.wrapT = RepeatWrapping;
  texture.magFilter = LinearFilter;
  texture.minFilter = LinearMipmapLinearFilter;
  texture.generateMipmaps = true;
  texture.anisotropy = 4;
  texture.needsUpdate = true;
  grainMade = texture;
  return texture;
}

/** Where a mat lies under a build that fills `box`: the sheet, and the field its lines cover, each
 * as its middle and half its size, all in mm. A printed mat's lines start where
 * the build does, so a board's edge lies on a line. */
export function matUnder(mat: Background["mat"], box: Box): { sheet: Vector4; field: Vector4 } {
  const [wide, deep] = [box.max[0] - box.min[0], box.max[2] - box.min[2]];
  const [x, z] = [(box.min[0] + box.max[0]) / 2, (box.min[2] + box.max[2]) / 2];
  if (mat?.print === undefined) {
    const half = (span: number) => (Math.ceil((span + 36) / 20) * 20) / 2 + 6;
    const inset = Math.max((mat?.corner ?? 0) * 0.5, 2.5);
    return { sheet: new Vector4(x, z, half(wide), half(deep)), field: new Vector4(x, z, half(wide) - inset, half(deep) - inset) };
  }
  const { rim: [side, front, back], clear = 20 } = mat.print;
  const long = (span: number) => (Math.ceil((span + 2 * clear) / 10) * 10) / 2;
  const [w, d] = [long(wide), long(deep)];
  const [fx, fz] = [box.min[0] - clear + w, box.max[2] + clear - d];
  return { sheet: new Vector4(fx, fz + (front - back) / 2, w + side, d + (front + back) / 2), field: new Vector4(fx, fz, w, d) };
}

/** One desk for every background. Its values are uniforms, so another background sets them and
 * compiles nothing. */
const FLOOR_GLSL = `
  uniform vec3 uBack; uniform vec3 uDesk; uniform vec3 uMat; uniform vec3 uLine; uniform vec2 uMiddle; uniform float uSpread; uniform float uFade; uniform vec3 uGrainBy;
  uniform vec4 uSheet; uniform vec2 uHas; uniform float uCorner; uniform vec2 uBorder; uniform vec3 uCell; uniform vec3 uInk; uniform vec3 uDot; uniform vec3 uOver; uniform vec2 uFrom; uniform vec4 uWide; uniform float uShade; uniform sampler2D uGrain;
  varying vec3 vLookWorld;
  float lookLine(vec2 p, float cell, float wide) {
    vec2 g = abs(fract(p / cell - 0.5) - 0.5) * cell; vec2 px = fwidth(p);
    vec2 on = (1.0 - smoothstep(vec2(wide * 0.5), vec2(wide * 0.5) + px, g)) * clamp(wide / px, 0.0, 1.0);
    return max(on.x, on.y);
  }
  float lookDot(vec2 p, float cell, float wide) {
    vec2 g = abs(fract(p / cell - 0.5) - 0.5) * cell; float px = max(fwidth(p.x), fwidth(p.y));
    return (1.0 - smoothstep(wide * 0.5, wide * 0.5 + px, length(g))) * clamp(wide / px, 0.0, 1.0);
  }
  float lookSlab(vec2 p, vec4 box, float round) { vec2 q = abs(p - box.xy) - box.zw + round; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - round; }
  ${PRINT_GLSL}
  vec3 lookDesk(vec2 at) {
    vec3 slow = texture2D(uGrain, at / vec2(420.0, 150.0)).rgb; vec3 fast = texture2D(uGrain, at / vec2(170.0, 60.0) + 0.37).rgb; vec3 near = texture2D(uGrain, at / 90.0).rgb;
    vec3 desk = uDesk * mix(1.0, (0.72 + 0.62 * slow.r) * (0.94 + 0.12 * fast.r), uGrainBy.x);
    desk *= 1.0 + uGrainBy.y * (0.6 * slow.b + 0.4 * near.b - 0.5) + uGrainBy.z * (near.g - 0.5);
    float px = max(fwidth(at.x), fwidth(at.y)); float edge = lookSlab(at, uSheet, uCorner);
    float inner = uPrint.w < 0.0 ? edge + max(uCorner * 0.5, 2.5) : lookSlab(at, uField, 0.0); vec2 from = at - uFrom; float lines;
    // Rings run on to the back and the right edge, and a cross on the field's border stays whole.
    float within = uCell.z > 2.5 ? max(edge, max(-from.x, from.y)) : uCell.z > 1.5 ? inner - 3.0 : inner;
    float inside = 1.0 - smoothstep(0.0, px, within);
    if (uCell.z < 0.5) lines = max(lookLine(from, uCell.x, uWide.x) * uWide.y, lookLine(from, uCell.x * uCell.y, uWide.z) * uWide.w);
    else if (uCell.z < 1.5) lines = lookDot(from, uCell.x, uWide.x) * uWide.y;
    else if (uCell.z < 2.5) {
      vec2 cross_ = abs(fract(from / (uCell.x * uCell.y) - 0.5) - 0.5) * uCell.x * uCell.y;
      lines = max(lookDot(from, uCell.x, uWide.x) * uWide.y, lookLine(from, uCell.x * uCell.y, uWide.z) * uWide.w * (1.0 - smoothstep(2.0, 2.0 + px, max(cross_.x, cross_.y))) * step(5.0, min(from.x, -from.y)));
    } else {
      float far = length(from); float bold = uCell.x * uCell.y;
      float thin_ = abs(fract(far / uCell.x - 0.5) - 0.5) * uCell.x; float thick_ = abs(fract(far / bold - 0.5) - 0.5) * bold;
      lines = max(lookStroke(thin_, uWide.x, px) * uWide.y, lookStroke(thick_, uWide.z, px) * uWide.w);
      // Each bold ring has a dot where the mark has its own.
      lines = max(lines, lookFill(length(from - vec2(0.616, -0.788) * bold * max(1.0, floor(far / bold + 0.5))) - 1.3, 2.6, px) * uWide.w);
    }
    if (uMark.w > 0.0 && uMark.w < 1.0) lines *= step(130.0 * uMark.z, length(from));
    lines *= uHas.y * mix(1.0, inside, uHas.x);
    lines = max(lines, uHas.x * uBorder.y * (1.0 - smoothstep(uBorder.x * 0.5, uBorder.x * 0.5 + px, abs(inner))));
    vec3 sheet = uMat * (0.97 + 0.06 * near.g);
    float off = smoothstep(-px, px, edge); float hem = edge;
    if (uPrint.w >= 0.0) {
      // The mat is 2 mm thick: its upper edge catches the lamp and it drops a shadow the other way.
      vec2 q = abs(at - uSheet.xy) - uSheet.zw + uCorner; vec2 out_ = normalize(max(q, 0.0) + step(q.yx, q.xy) * 0.001) * sign(at - uSheet.xy);
      vec2 lamp = normalize(uOver.xz);
      sheet *= 1.0 + 0.55 * dot(out_, lamp) * smoothstep(-0.9 - px, -0.45, edge);
      hem = lookSlab(at + lamp * 1.6, uSheet, uCorner);
    }
    vec3 under = mix(sheet, desk * (1.0 - smoothstep(6.0, 0.0, hem) * 0.5), off);
    vec3 floor_ = mix(mix(desk, under, uHas.x), uLine, lines);
    if (uPrint.w >= 0.0 && edge < 0.0) {
      vec2 print_ = lookPrint(at, px);
      floor_ = mix(mix(floor_, uInk, print_.x), uDot, print_.y);
    }
    float away = length(at - uMiddle) / uSpread;
    return mix(uBack, floor_, exp(-uFade * away * away));
  }
`;

/** The floor in one plane: its colour, the lamp's shadow, the shade under the board and the light
 * of lit LEDs. */
export function LookFloor({ boxes, look, on, relief }: { boxes: readonly Box[]; look: Look; on: Background; relief: Relief }) {
  const box = useMemo(() => union(boxes), [boxes]);
  const wide = box.max[0] - box.min[0];
  const deep = box.max[2] - box.min[2];
  const x = (box.min[0] + box.max[0]) / 2;
  const z = (box.min[2] + box.max[2]) / 2;
  const spread = Math.max(150, Math.hypot(wide, deep) * 1.25);
  const flat = look.id === "drawn";
  const { material, uniforms } = useMemo(() => {
    const made = new ShadowMaterial();
    made.transparent = false;
    made.customProgramCacheKey = () => `floor:${flat}`;
    const values = {
      uBack: { value: new Color() },
      uDesk: { value: new Color() },
      uMat: { value: new Color() },
      uLine: { value: new Color() },
      uMiddle: { value: new Vector2() },
      uSpread: { value: 1 },
      uFade: { value: 0 },
      uGrainBy: { value: new Vector3() },
      uSheet: { value: new Vector4() },
      uHas: { value: new Vector2() },
      uCorner: { value: 0 },
      uBorder: { value: new Vector2() },
      uCell: { value: new Vector3() },
      uWide: { value: new Vector4() },
      uShade: { value: 0 },
      uInk: { value: new Color() },
      uDot: { value: new Color("#e85d04") },
      uOver: { value: new Vector3() },
      uFrom: { value: new Vector2() },
      uLetters: { value: letters() },
      uField: { value: new Vector4() },
      /** Ticks, how high a number is, whether they run all around, and the angles' radius. Below 0: no print. */
      uPrint: { value: new Vector4() },
      uEach: { value: 1 },
      /** The middle of the ring, mm for each unit of its drawing, and 1 for the ring, 2 for the word or 0.5 for a ring on the zero. */
      uMark: { value: new Vector4() },
      uGrain: { value: grain() },
    };
    made.onBeforeCompile = (shader) => {
      Object.assign(shader.uniforms, values, relief.uniforms);
      shader.vertexShader = shader.vertexShader
        .replace("#include <common>", "#include <common>\nvarying vec3 vLookWorld;")
        .replace("#include <project_vertex>", "#include <project_vertex>\nvLookWorld = (modelMatrix * vec4(transformed, 1.0)).xyz;");
      shader.fragmentShader = shader.fragmentShader
        .replace("#include <common>", `#include <common>\n${FLOOR_GLSL}\n${RELIEF_GLSL}`)
        .replace(
          /gl_FragColor = vec4\(.*?\);/,
          `vec3 floor_ = lookDesk(vLookWorld.xz);
          float sky = lookShade(vLookWorld, vec3(0.0, 1.0, 0.0));
          float shadow = getShadowMask();
          ${flat ? "float dim = 1.0 - uShade * max(1.0 - shadow, 0.6 * (1.0 - smoothstep(0.2, 0.6, sky)));" : "float dim = (1.0 - uShade * (1.0 - shadow)) * mix(1.0, sky, 0.85);"}
          gl_FragColor = vec4(floor_ * dim + lookGlow(vLookWorld) * (floor_ * 0.8 + 0.05), 1.0);`
        );
    };
    return { material: made, uniforms: values };
  }, [flat, relief]);
  useEffect(() => () => material.dispose(), [material]);
  useLayoutEffect(() => {
    const { lines, mat, grain: by } = on;
    uniforms.uBack.value.set(on.back);
    uniforms.uDesk.value.set(on.desk);
    uniforms.uMat.value.set(mat?.colour ?? on.desk);
    uniforms.uLine.value.set(lines?.colour ?? on.desk);
    uniforms.uMiddle.value.set(x, z);
    uniforms.uSpread.value = spread;
    uniforms.uFade.value = on.fade;
    uniforms.uGrainBy.value.set(by?.wood ?? 0, by?.cloud ?? 0, by?.speck ?? 0);
    const { sheet, field } = matUnder(mat, box);
    uniforms.uSheet.value.copy(sheet);
    uniforms.uField.value.copy(field);
    const print = mat?.print;
    uniforms.uInk.value.set(print?.ink ?? on.desk);
    uniforms.uOver.value.set(...on.key.from);
    uniforms.uPrint.value.set(print?.ticks ?? 0, print?.numbers?.high ?? 0, print?.numbers?.around === true ? 1 : 0, print === undefined ? -1 : (print.angles ?? 0));
    uniforms.uEach.value = print?.numbers?.every ?? 1;
    if (print === undefined) uniforms.uFrom.value.set(sheet.x - sheet.z, sheet.y - sheet.w);
    else uniforms.uFrom.value.set(field.x - field.z, field.y + field.w);
    if (print?.mark === undefined) uniforms.uMark.value.set(0, 0, 1, 0);
    else {
      const { as, high, in: deep } = print.mark;
      if (deep === "zero") uniforms.uMark.value.set(field.x - field.z, field.y + field.w, high / MARK_UNITS, 0.5);
      else uniforms.uMark.value.set(field.x + field.z - high * MARK_WIDE[as] + high / 2, sheet.y - sheet.w + deep, high / MARK_UNITS, as === "word" ? 2 : 1);
    }
    uniforms.uHas.value.set(mat === undefined ? 0 : 1, lines === undefined ? 0 : 1);
    uniforms.uCorner.value = mat?.corner ?? 0;
    uniforms.uBorder.value.set(...(mat?.border ?? ([0, 0] as const)));
    uniforms.uCell.value.set(lines?.cell ?? 1, lines?.bold ?? 1, ["lines", "dots", "crosses", "rings"].indexOf(lines?.as ?? "lines"));
    uniforms.uWide.value.set(...(lines?.thin ?? ([0, 0] as const)), ...(lines?.thick ?? ([0, 0] as const)));
    uniforms.uShade.value = on.shade;
  }, [box, on, spread, uniforms, x, z]);
  return (
    <mesh material={material} name="stage-mat" position={[x, box.min[1] - 0.5, z]} receiveShadow renderOrder={-20} rotation={[-Math.PI / 2, 0, 0]}>
      <planeGeometry args={[spread * 6, spread * 6]} />
    </mesh>
  );
}

/** The last step of a frame: bright light rolls off before it clips, so a highlight keeps its
 * shape and a lit LED its colour, and a grain finer than one shade breaks up bands in the dark. */
export class Develop extends Effect {
  constructor() {
    super(
      "Develop",
      `float lookNoise(vec2 p) { return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715)))); }
      void mainImage(const in vec4 inputColor, const in vec2 uv, out vec4 outputColor) {
        vec3 c = max(inputColor.rgb, 0.0); const float a = 0.62;
        vec3 over = max(c - a, 0.0) / (1.0 - a);
        c = mix(c, a + (1.0 - a) * (1.0 - exp(-over)), step(a, c));
        c += (lookNoise(gl_FragCoord.xy) - 0.5) * 0.012 * sqrt(c + 0.0004);
        outputColor = vec4(c, inputColor.a);
      }`,
      { blendFunction: BlendFunction.SRC }
    );
  }
}
