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
  Vector4,
  type WebGLRenderer,
} from "three";
import { type Box, union } from "./camera-frame";
import type { DrawnScene } from "./draw";
import { shared } from "./dress";
import { type Look, type LookId, stageOf } from "./look";
import { type Relief, RELIEF_GLSL } from "./relief";

/** A panel of light in the room, by its middle, its size and how bright it is. */
type Panel = readonly [x: number, y: number, z: number, wide: number, high: number, light: number, colour?: string];

const ROOMS: Readonly<Record<Exclude<LookId, "now" | "drawn">, { readonly up: string; readonly side: string; readonly down: string; readonly panels: readonly Panel[] }>> = {
  // One large soft box overhead and to the left, a strip behind, and a dim one opposite.
  studio: {
    up: "#a9aeb8",
    side: "#b4b8c0",
    down: "#6a6c72",
    panels: [
      [-5, 7, 1, 7, 6, 5],
      [2, 5, -8, 10, 1.6, 8],
      [9, 3, 2, 2.4, 5, 3, "#dfe8ff"],
    ],
  },
  // A window on the left in four panes, and a warm room.
  bench: {
    up: "#b3aa9c",
    side: "#a89c8c",
    down: "#6b6052",
    panels: [
      [-8, 6.2, -4.6, 2.6, 2.6, 15, "#f3f7ff"],
      [-8, 6.2, -1.6, 2.6, 2.6, 15, "#f3f7ff"],
      [-8, 3.2, -4.6, 2.6, 2.6, 11, "#f3f7ff"],
      [-8, 3.2, -1.6, 2.6, 2.6, 11, "#f3f7ff"],
      [5, 7, 4, 2.5, 2.5, 5, "#ffd9a8"],
    ],
  },
};

const rooms = new WeakMap<WebGLRenderer, Map<string, Texture>>();

/** The look's room as an image that lights every surface, made once for each renderer. */
export function lookRoom(gl: WebGLRenderer, id: LookId): Texture {
  const key = id === "bench" ? "bench" : "studio";
  let made = rooms.get(gl);
  if (made === undefined) rooms.set(gl, (made = new Map()));
  const ready = made.get(key);
  if (ready !== undefined) return ready;
  const { up, side, down, panels } = ROOMS[key];
  const scene = new Scene();
  const walls = new ShaderMaterial({
    side: BackSide,
    uniforms: { up: { value: new Color(up) }, side_: { value: new Color(side) }, down: { value: new Color(down) } },
    vertexShader: "varying vec3 vAt; void main() { vAt = normalize(position); gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
    fragmentShader: "uniform vec3 up; uniform vec3 side_; uniform vec3 down; varying vec3 vAt; void main() { float h = normalize(vAt).y; gl_FragColor = vec4(h > 0.0 ? mix(side_, up, h) : mix(side_, down, min(1.0, -h * 2.5)), 1.0); }",
  });
  scene.add(new Mesh(new SphereGeometry(20, 24, 16), walls));
  for (const [x, y, z, wide, high, light, colour] of panels) {
    const panel = new Mesh(new PlaneGeometry(wide, high), new MeshBasicMaterial({ color: new Color(colour ?? "#ffffff").multiplyScalar(light), side: 2 }));
    panel.position.set(x, y, z);
    panel.lookAt(0, 0, 0);
    scene.add(panel);
  }
  const pmrem = new PMREMGenerator(gl);
  const texture = pmrem.fromScene(scene, 0.02).texture;
  pmrem.dispose();
  scene.traverse((object) => {
    if (!(object instanceof Mesh)) return;
    object.geometry.dispose();
    object.material.dispose();
  });
  made.set(key, texture);
  return texture;
}

/** The one lamp that casts a shadow. The room lights the rest. Its shadow is drawn again only when
 * the relief says something moved. */
export function LookLight({ boxes, look, relief, built }: { boxes: readonly Box[]; look: Look; relief: Relief; built: DrawnScene }) {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  const lamp = useRef<DirectionalLight>(null);
  const { key } = stageOf(look);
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

/** Fine grain for the desk, made once: streaks along x, which wrap at every side. */
function grain(): DataTexture {
  const n = 256;
  const data = new Uint8Array(n * n * 4);
  let seed = 7;
  const next = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  const waves = Array.from({ length: 42 }, () => ({ fy: Math.ceil(next() * 46), fx: Math.floor(next() * 3), at: next() * 6.283, by: next() }));
  for (let y = 0; y < n; y += 1) {
    for (let x = 0; x < n; x += 1) {
      let v = 0;
      for (const w of waves) v += (w.by * Math.sin(6.283 * ((w.fy * y) / n + (w.fx * x) / n) + w.at + 1.4 * Math.sin((6.283 * x) / n + w.at))) / (1 + w.fy * 0.05);
      const k = 4 * (y * n + x);
      data[k] = Math.max(0, Math.min(255, 128 + v * 9));
      data[k + 1] = Math.floor(next() * 255);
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
  return texture;
}

const FLOOR_GLSL = `
  uniform vec3 uGround; uniform vec3 uBack; uniform vec3 uFloor; uniform vec3 uLine; uniform vec2 uMiddle; uniform vec2 uSpread; uniform vec4 uMat; uniform float uShade; uniform sampler2D uGrain;
  varying vec3 vLookWorld;
  float lookLine(vec2 p, float cell, float wide) {
    vec2 g = abs(fract(p / cell - 0.5) - 0.5) * cell; vec2 px = fwidth(p);
    vec2 on = (1.0 - smoothstep(vec2(wide * 0.5), vec2(wide * 0.5) + px, g)) * clamp(wide / px, 0.0, 1.0);
    return max(on.x, on.y);
  }
  float lookSlab(vec2 p, vec4 box, float round) { vec2 q = abs(p - box.xy) - box.zw + round; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - round; }
`;

const PATTERN: Readonly<Record<Exclude<LookId, "now">, string>> = {
  studio: `vec3 floor_ = uFloor; float away = length((at - uMiddle) / uSpread); floor_ = mix(uGround, floor_, exp(-2.4 * away * away));`,
  bench: `
    float edge = lookSlab(at, uMat, 5.0); float px = max(fwidth(at.x), fwidth(at.y));
    vec3 wood = uGround * (0.72 + 0.62 * texture2D(uGrain, at / vec2(420.0, 150.0)).r) * (0.94 + 0.12 * texture2D(uGrain, at / vec2(170.0, 60.0) + 0.37).r);
    float inner = lookSlab(at, uMat - vec4(0.0, 0.0, 6.0, 6.0), 1.0);
    vec2 onMat = at - (uMat.xy - uMat.zw);
    float lines = max(lookLine(onMat, 10.0, 0.16) * 0.3, lookLine(onMat, 50.0, 0.3) * 0.62) * (1.0 - smoothstep(0.0, px, inner));
    lines = max(lines, 0.7 * (1.0 - smoothstep(0.15, 0.15 + px, abs(inner))));
    vec3 mat_ = mix(uFloor * (0.97 + 0.06 * texture2D(uGrain, at / 14.0).g), uLine, lines);
    float drop = smoothstep(6.0, 0.0, edge) * 0.5;
    vec3 floor_ = mix(mat_, wood * (1.0 - drop), smoothstep(-px, px, edge));
    float away = length((at - uMiddle) / uSpread); floor_ *= 0.35 + 0.65 * exp(-1.1 * away * away); floor_ = mix(floor_, uBack, smoothstep(0.6, 2.4, away));`,
  drawn: `
    vec2 cell = abs(fract(at / 10.0 - 0.5) - 0.5) * 10.0; float px = max(fwidth(at.x), fwidth(at.y));
    float dot_ = 1.0 - smoothstep(0.42, 0.42 + px, length(cell)); vec3 floor_ = mix(uFloor, uLine, dot_ * clamp(0.9 / px, 0.0, 1.0));
    float away = length((at - uMiddle) / uSpread); floor_ = mix(floor_, uGround, smoothstep(0.3, 1.0, away));`,
};

/** The colour behind the floor, which the floor fades into. */
export function backOf(look: Look): Color {
  return new Color(stageOf(look).ground).multiplyScalar(look.id === "bench" ? 0.4 : 1);
}

/** The floor in one plane: its colour, the lamp's shadow, the shade under the board and the light
 * of lit LEDs. */
export function LookFloor({ boxes, look, relief }: { boxes: readonly Box[]; look: Look; relief: Relief }) {
  const box = useMemo(() => union(boxes), [boxes]);
  const stage = stageOf(look);
  const wide = box.max[0] - box.min[0];
  const deep = box.max[2] - box.min[2];
  const x = (box.min[0] + box.max[0]) / 2;
  const z = (box.min[2] + box.max[2]) / 2;
  const spread = Math.max(150, Math.hypot(wide, deep) * 1.25);
  const material = useMemo(() => {
    const id = look.id === "now" ? "studio" : look.id;
    const made = new ShadowMaterial();
    made.transparent = false;
    made.customProgramCacheKey = () => `floor:${id}`;
    const half = (span: number) => (Math.ceil((span + 36) / 20) * 20) / 2 + 6;
    const uniforms = {
      uGround: { value: new Color(stage.ground) },
      uBack: { value: backOf(look) },
      uFloor: { value: new Color(stage.floor) },
      uLine: { value: new Color(stage.line ?? stage.floor) },
      uMiddle: { value: new Vector2(x, z) },
      uSpread: { value: new Vector2(spread, spread) },
      uMat: { value: new Vector4(x, z, half(wide), half(deep)) },
      uShade: { value: stage.shade },
      uGrain: { value: id === "bench" ? grain() : null },
    };
    made.onBeforeCompile = (shader) => {
      Object.assign(shader.uniforms, uniforms, relief.uniforms);
      shader.vertexShader = shader.vertexShader
        .replace("#include <common>", "#include <common>\nvarying vec3 vLookWorld;")
        .replace("#include <project_vertex>", "#include <project_vertex>\nvLookWorld = (modelMatrix * vec4(transformed, 1.0)).xyz;");
      shader.fragmentShader = shader.fragmentShader
        .replace("#include <common>", `#include <common>\n${FLOOR_GLSL}\n${RELIEF_GLSL}`)
        .replace(
          /gl_FragColor = vec4\(.*?\);/,
          `vec2 at = vLookWorld.xz; ${PATTERN[id]}
          float sky = lookShade(vLookWorld, vec3(0.0, 1.0, 0.0));
          float shadow = getShadowMask();
          ${id === "drawn" ? "float dim = 1.0 - uShade * max(1.0 - shadow, 0.6 * (1.0 - smoothstep(0.2, 0.6, sky)));" : "float dim = (1.0 - uShade * (1.0 - shadow)) * mix(1.0, sky, 0.85);"}
          gl_FragColor = vec4(floor_ * dim + lookGlow(vLookWorld) * (floor_ * 0.8 + 0.05), 1.0);`
        );
    };
    return made;
  }, [deep, look.id, relief, spread, stage, wide, x, z]);
  useEffect(() => () => material.dispose(), [material]);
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
