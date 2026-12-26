// The stage: the light of a background, the shade where things touch, and the floor.

import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useLayoutEffect, useMemo, useRef } from "react";
import {
  BackSide,
  CanvasTexture,
  Color,
  type DirectionalLight,
  Mesh,
  MeshLambertMaterial,
  MeshStandardMaterial,
  type Object3D,
  PCFShadowMap,
  PMREMGenerator,
  type Texture,
  Vector4,
  type WebGLRenderer,
} from "three";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import type { Background } from "./backgrounds";
import { type Box, union } from "./camera-frame";
import type { DrawnScene } from "./draw";
import { SHADE_LAYER, Shade, shaded } from "./shade";

/** The floor lies this far under the lowest mesh, so the two never share a depth. */
const FLOOR_MM = 0.5;
/** Where the lamp stands from the build. */
const LAMP = [-0.8, 1, -0.1] as const;
const METAL_ROOM = 0.6;

const chips = new WeakMap<WebGLRenderer, boolean>();

/** Whether a graphics card draws the page, by the name the browser gives its renderer. Without one
 * the edges stay jagged and the shadow is drawn smaller. */
export function hasCard(gl: WebGLRenderer): boolean {
  let card = chips.get(gl);
  if (card === undefined) {
    const context = gl.getContext();
    const info = context.getExtension("WEBGL_debug_renderer_info");
    const name = String(context.getParameter(info?.UNMASKED_RENDERER_WEBGL ?? context.RENDERER));
    card = !/swiftshader|llvmpipe|softpipe|software|basic render/i.test(name);
    chips.set(gl, card);
  }
  return card;
}

const rooms = new WeakMap<WebGLRenderer, Texture>();

/** The room metal mirrors, made once per renderer. */
function roomTexture(gl: WebGLRenderer): Texture {
  let texture = rooms.get(gl);
  if (texture === undefined) {
    const pmrem = new PMREMGenerator(gl);
    const room = new RoomEnvironment();
    texture = pmrem.fromScene(room, 0.04).texture;
    room.dispose();
    pmrem.dispose();
    rooms.set(gl, texture);
  }
  return texture;
}

/** Lets each mesh under `root` cast and take shadow and shade, and gives metal its room. A
 * material's metal and roughness are the GLB's. */
export function dress(root: Object3D, gl: WebGLRenderer, shade: Shade): void {
  root.traverse((object) => {
    if (!(object instanceof Mesh)) return;
    object.castShadow = true;
    object.receiveShadow = true;
    for (const material of Array.isArray(object.material) ? object.material : [object.material]) {
      if (!(material instanceof MeshStandardMaterial)) continue;
      // What a person sees through shades nothing under it.
      if (!material.transparent) object.layers.enable(SHADE_LAYER);
      // A pin or a shell is open. The back faces cast, so the shadow keeps the part's shape.
      material.shadowSide = BackSide;
      if (material.metalness >= 0.5) {
        material.envMap = roomTexture(gl);
        material.envMapIntensity = METAL_ROOM;
        // Seen from the top, metal mirrors a wall of the room and not the lamp on its ceiling.
        material.envMapRotation.set(0.7, 0, 0);
      }
      shaded(material, shade);
    }
  });
}

/** The background's light, and the shadow and the shade under it. The shade is drawn once, and the
 * shadow again when a joint of `built` moved. */
export function StageLights({ built, on, shade }: { built: Pick<DrawnScene, "boxes" | "slides" | "turns">; on: Background; shade: Shade }) {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  const light = useRef<DirectionalLight>(null);
  const stands = useRef("");
  const px = hasCard(gl) ? 2048 : 1024;
  useLayoutEffect(() => {
    const lamp = light.current;
    if (lamp === null) return;
    gl.shadowMap.enabled = true;
    gl.shadowMap.type = PCFShadowMap;
    gl.shadowMap.autoUpdate = false;
    const box = union(built.boxes);
    const half = Math.max(Math.hypot(box.max[0] - box.min[0], box.max[2] - box.min[2]) / 2 + 6, 30);
    lamp.target.position.set((box.min[0] + box.max[0]) / 2, box.min[1], (box.min[2] + box.max[2]) / 2);
    lamp.target.updateMatrixWorld();
    lamp.position.set(...LAMP).setLength(half * 3).add(lamp.target.position);
    const { shadow } = lamp;
    Object.assign(shadow.camera, { left: -half, right: half, top: half, bottom: -half, near: half * 0.6, far: half * 6 });
    shadow.camera.updateProjectionMatrix();
    // The blur is a length on the floor, so a small board and a large one cast the same soft edge.
    shadow.radius = Math.min((0.45 * px) / half, 9);
    shadow.bias = -0.0006;
    shadow.normalBias = 0.05;
    shade.cover(box, box.min[1] - FLOOR_MM);
    const again = () => {
      stands.current = "";
    };
    again();
    gl.domElement.addEventListener("webglcontextrestored", again);
    return () => gl.domElement.removeEventListener("webglcontextrestored", again);
  }, [built, gl, px, shade]);
  // After the frame's pose, and before the composer draws it.
  useFrame(() => {
    const now = JSON.stringify([built.slides.map(({ node }) => node.position), built.turns.map(({ node }) => node.quaternion.toArray())]);
    if (now === stands.current) return;
    if (stands.current === "") {
      // What moves casts its shadow and no shade, or it would leave its shade behind.
      for (const { node } of [...built.slides, ...built.turns]) node.traverse(({ layers }) => layers.disable(SHADE_LAYER));
      shade.draw(gl, scene);
    }
    stands.current = now;
    gl.shadowMap.needsUpdate = true;
  }, 0.5);
  const [above, below, strength] = on.room;
  return (
    <>
      <hemisphereLight color={above} groundColor={below} intensity={strength} />
      <directionalLight castShadow intensity={on.lamp} ref={light} shadow-mapSize={[px, px]} />
    </>
  );
}

const FLOOR = {
  pars: `
uniform vec3 uBack; uniform vec3 uMat; uniform vec3 uLine; uniform vec4 uSheet; uniform vec4 uCell; uniform vec4 uWide; uniform vec4 uFar; uniform sampler2D uPrint;
float line(vec2 p, float cell, float wide) {
  vec2 g = abs(fract(p / cell - 0.5) - 0.5) * cell; vec2 px = fwidth(p);
  vec2 on = (1.0 - smoothstep(vec2(wide * 0.5), vec2(wide * 0.5) + px, g)) * clamp(wide / px, 0.0, 1.0);
  return max(on.x, on.y);
}
float wood(vec2 p) {
  p.y += 2.2 * sin(p.x * 0.021 + p.y * 0.05); float sum = 0.0;
  for (float k = 1.0; k < 7.0; k++) sum += sin(p.y * k * k * 0.13 + 1.7 * sin(p.x * 0.013 * k + k) + k * 2.4) / (1.0 + 0.4 * k);
  return sum;
}`,
  colour: `
vec2 at = vShadeAt.xz; vec2 from = abs(at - uSheet.xy) - uSheet.zw + uCell.z; float px = fwidth(at.x) + fwidth(at.y);
float edge = length(max(from, 0.0)) + min(max(from.x, from.y), 0.0) - uCell.z;
float mat_ = uCell.w * (1.0 - smoothstep(-0.5 * px, 0.5 * px, edge));
if (uFar.z > 0.0 && mat_ < 1.0) diffuseColor.rgb *= 1.0 + uFar.z * 0.13 * wood(at);
diffuseColor.rgb = mix(diffuseColor.rgb * (1.0 - 0.5 * uCell.w * smoothstep(6.0, 0.0, edge)), uMat, mat_);
vec2 grid = at - uSheet.xy + uSheet.zw;
if (uWide.x > 0.0) {
float inner = edge + max(uCell.z * 0.5, 2.5);
float lines = max(line(grid, uCell.x, uWide.x) * uWide.y, line(grid, uCell.x * uCell.y, uWide.z) * uWide.w) * mix(1.0, step(inner, 0.0), uCell.w);
lines = max(lines, uCell.w * uWide.w * (1.0 - smoothstep(uWide.z * 0.5, uWide.z * 0.5 + px, abs(inner))));
diffuseColor.rgb = mix(diffuseColor.rgb, uLine, lines);
}
if (uFar.w > 0.0) { vec4 print = texture2D(uPrint, grid / (2.0 * uSheet.zw)); diffuseColor.rgb = mix(diffuseColor.rgb, print.rgb, print.a * mat_); }`,
  // It ends in the colour behind it, so the floor has no edge.
  last: "float away = length(at - uSheet.xy) / uFar.x; outgoingLight = mix(uBack, outgoingLight, exp(-uFar.y * away * away));",
};

/** The most pixels a mat's print is wide or deep. */
const PRINT_PX = 4096;

/** What is printed on a mat `wide` by `deep` mm, as a picture. */
function printed(mat: Background["mat"], wide: number, deep: number): CanvasTexture {
  const canvas = document.createElement("canvas");
  const prints = mat?.prints ?? [];
  const scale = prints.length === 0 ? 0 : Math.min(16, PRINT_PX / Math.max(wide, deep));
  canvas.width = Math.max(1, wide * scale);
  canvas.height = Math.max(1, deep * scale);
  const context = canvas.getContext("2d");
  for (const { path, colour, corner } of prints) {
    if (context === null) break;
    context.setTransform(scale, 0, 0, scale, corner[0] < 0 ? 0 : canvas.width, corner[1] < 0 ? 0 : canvas.height);
    context.fillStyle = colour;
    context.fill(new Path2D(path));
  }
  const texture = new CanvasTexture(canvas);
  texture.colorSpace = "srgb";
  texture.flipY = false;
  texture.anisotropy = 4;
  return texture;
}

/** The floor in one plane. Its values are uniforms, so another background compiles nothing. */
export function StageFloor({ boxes, on, shade }: { boxes: readonly Box[]; on: Background; shade: Shade }) {
  const { x, y, z, wide, deep } = useMemo(() => {
    const { min, max } = union(boxes);
    // The mat is a whole number of bold lines around the build, with a border.
    const span = (axis: 0 | 2) => Math.ceil((max[axis] - min[axis] + 36) / 20) * 20 + 12;
    return { x: (min[0] + max[0]) / 2, y: min[1] - FLOOR_MM, z: (min[2] + max[2]) / 2, wide: span(0), deep: span(2) };
  }, [boxes]);
  const { material, values } = useMemo(() => {
    const material = new MeshLambertMaterial({ dithering: true });
    const values = {
      uBack: { value: new Color() },
      uMat: { value: new Color() },
      uLine: { value: new Color() },
      /** The mat's middle and half its size. */
      uSheet: { value: new Vector4() },
      /** A line's cell and how many make a bold one, the mat's corner, and 1 with a mat. */
      uCell: { value: new Vector4() },
      uWide: { value: new Vector4() },
      /** How far the desk reaches, how soon it fades, its grain, and 1 with a print on the mat. */
      uFar: { value: [1, 0, 0, 0] },
      uPrint: { value: null as Texture | null },
    };
    shaded(material, shade, FLOOR, values);
    return { material, values };
  }, [shade]);
  useEffect(() => () => material.dispose(), [material]);
  const far = Math.max(150, Math.hypot(wide, deep));
  useLayoutEffect(() => {
    const { mat, lines } = on;
    material.color.set(on.desk);
    values.uBack.value.set(on.back);
    values.uMat.value.set(mat?.colour ?? on.desk);
    values.uLine.value.set(lines?.colour ?? on.desk);
    values.uSheet.value.set(x, z, wide / 2, deep / 2);
    values.uCell.value.set(lines?.cell ?? 1, lines?.bold ?? 1, mat?.corner ?? 0, mat === undefined ? 0 : 1);
    values.uWide.value.set(...(lines?.thin ?? ([0, 0] as const)), ...(lines?.thick ?? ([0, 0] as const)));
    values.uFar.value = [far, on.fade, on.wood ?? 0, mat?.prints === undefined ? 0 : 1];
    const print = printed(mat, wide, deep);
    values.uPrint.value = print;
    return () => print.dispose();
  }, [deep, far, material, on, values, wide, x, z]);
  return (
    <mesh material={material} name="stage-mat" position={[x, y, z]} receiveShadow renderOrder={-20} rotation={[-Math.PI / 2, 0, 0]}>
      <planeGeometry args={[far * 8, far * 8]} />
    </mesh>
  );
}
