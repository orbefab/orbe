// The stage: the light of a background, the shade where things touch, and the floor.

import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useLayoutEffect, useMemo, useRef } from "react";
import {
  BackSide,
  CanvasTexture,
  Color,
  type DirectionalLight,
  DoubleSide,
  Euler,
  type HemisphereLight,
  MathUtils,
  Mesh,
  MeshLambertMaterial,
  MeshStandardMaterial,
  type Object3D,
  PCFShadowMap,
  PMREMGenerator,
  RGFormat,
  type Texture,
  Vector3,
  Vector4,
  type WebGLRenderer,
} from "three";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import type { Background, Print } from "./backgrounds";
import { floorOf, heightOver, roomTurn } from "./below";
import { type Box, union } from "./camera-frame";
import type { DrawnScene } from "./draw";
import { SHADE_LAYER, Shade, shaded } from "./shade";

/** Where the lamp stands from the build. */
const LAMP = [-0.8, 1, -0.1] as const;
const METAL_ROOM = 0.6;
/** How the room that metal mirrors is turned. Seen from the top, metal then mirrors a wall of the
 * room and not the lamp on its ceiling. */
const METAL_TURN = 0.7;
const metalRoom = new Euler(METAL_TURN, 0, 0);

/** The line from left to right, which the room turns about. */
const ACROSS = new Vector3(1, 0, 0);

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
        material.envMapRotation = metalRoom;
      }
      shaded(material, shade);
    }
  });
}

/** The background's light, and the shadow and the shade under it. The shade is drawn once for each
 * side of the floor the camera comes to, and the shadow again when a joint of `built` moved. Under
 * the floor the light has turned right over, so what faces the camera is lit there too. */
export function StageLights({ built, on, shade }: { built: Pick<DrawnScene, "boxes" | "slides" | "turns">; on: Background; shade: Shade }) {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  const light = useRef<DirectionalLight>(null);
  const sky = useRef<HemisphereLight>(null);
  const stands = useRef("");
  const all = useMemo(() => union(built.boxes), [built]);
  const side = useRef({ below: false, turn: 0 });
  const px = hasCard(gl) ? 2048 : 1024;
  useLayoutEffect(() => {
    const lamp = light.current;
    if (lamp === null) return;
    gl.shadowMap.enabled = true;
    gl.shadowMap.type = PCFShadowMap;
    gl.shadowMap.autoUpdate = false;
    const box = all;
    const half = Math.max(Math.hypot(box.max[0] - box.min[0], box.max[2] - box.min[2]) / 2 + 6, 30);
    lamp.target.position.set((box.min[0] + box.max[0]) / 2, box.min[1], (box.min[2] + box.max[2]) / 2);
    lamp.target.updateMatrixWorld();
    side.current.turn = Number.NaN;
    const { shadow } = lamp;
    Object.assign(shadow.camera, { left: -half, right: half, top: half, bottom: -half, near: half * 0.6, far: half * 6 });
    shadow.camera.updateProjectionMatrix();
    // The blur is a length on the floor, so a small board and a large one cast the same soft edge.
    shadow.radius = Math.min((0.45 * px) / half, 9);
    shadow.bias = -0.0006;
    shadow.normalBias = 0.05;
    const again = () => {
      stands.current = "";
    };
    again();
    gl.domElement.addEventListener("webglcontextrestored", again);
    return () => gl.domElement.removeEventListener("webglcontextrestored", again);
  }, [all, built, gl, px]);
  // After the frame's pose, and before the composer draws it.
  useFrame(({ camera }) => {
    const height = heightOver(all, camera.position);
    const [lamp, turn, below] = [light.current, roomTurn(height), height < 0];
    if (turn !== side.current.turn && lamp !== null) {
      side.current.turn = turn;
      metalRoom.x = METAL_TURN + turn;
      sky.current?.position.set(0, Math.cos(turn), Math.sin(turn));
      const from = lamp.shadow.camera.right * 3;
      lamp.position.set(...LAMP).setLength(from).applyAxisAngle(ACROSS, turn).add(lamp.target.position);
      gl.shadowMap.needsUpdate = true;
    }
    // The shade is seen from one side at a time. It lifts while the camera is in the floor's plane,
    // where nobody sees it change sides.
    shade.uniforms.uShadeRise.value.z = MathUtils.smoothstep(Math.abs(height), 0, 0.12);
    if (below !== side.current.below) stands.current = "";
    side.current.below = below;
    const now = JSON.stringify([built.slides.map(({ node }) => node.position), built.turns.map(({ node }) => node.quaternion.toArray())]);
    if (now === stands.current) return;
    if (stands.current === "") {
      // What moves casts its shadow and no shade, or it would leave its shade behind.
      for (const { node } of [...built.slides, ...built.turns]) node.traverse(({ layers }) => layers.disable(SHADE_LAYER));
      shade.cover(all, floorOf(all), below);
      shade.draw(gl, scene);
    }
    stands.current = now;
    gl.shadowMap.needsUpdate = true;
  }, 0.5);
  const [above, below, strength] = on.room;
  return (
    <>
      <hemisphereLight color={above} groundColor={below} intensity={strength} ref={sky} />
      <directionalLight castShadow intensity={on.lamp} ref={light} shadow-mapSize={[px, px]} />
    </>
  );
}

/** How wide orbe's ring is on every background. */
const RING_MM = 10;

const FLOOR = {
  // Seen from below, it lies behind everything.
  place: "\nif (uHeight < 0.0) gl_Position.z = gl_Position.w * 0.99999;",
  pars: `
uniform float uHeight; uniform vec3 uBack; uniform vec3 uMat; uniform vec3 uLine; uniform vec3 uInk; uniform vec3 uFar; uniform vec4 uSheet; uniform vec4 uField; uniform vec4 uCell; uniform vec4 uWide; uniform vec4 uRing; uniform vec3 uEdge; uniform sampler2D uPrint;
float line(vec2 p, float cell, float wide) {
  vec2 g = abs(fract(p / cell - 0.5) - 0.5) * cell; vec2 px = fwidth(p);
  vec2 on = (1.0 - smoothstep(vec2(wide * 0.5), vec2(wide * 0.5) + px, g)) * clamp(wide / px, 0.0, 1.0);
  return max(on.x, on.y);
}
float slab(vec2 p, vec4 box, float corner) { vec2 q = abs(p - box.xy) - box.zw + corner; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - corner; }
float wood(vec2 p) {
  p.y += 2.2 * sin(p.x * 0.021 + p.y * 0.05); float sum = 0.0;
  for (float k = 1.0; k < 7.0; k++) sum += sin(p.y * k * k * 0.13 + 1.7 * sin(p.x * 0.013 * k + k) + k * 2.4) / (1.0 + 0.4 * k);
  return sum;
}
// How strong the lines are at p from their zero. A mat's end at its field, whose edge is at off.
float lines(vec2 p, float off, float edge, float px) {
  float bold = uCell.x * uCell.y; vec2 q = uCell.w > 1.5 ? vec2(length(p)) : p;
  float thin = line(q, uCell.x, uWide.x) * uWide.y; float thick = line(q, bold, uWide.z) * uWide.w;
  if (uCell.w > 0.5 && uCell.w < 1.5) {
    vec2 dot_ = (fract(p / uCell.x - 0.5) - 0.5) * uCell.x; vec2 arm = abs(fract(p / bold - 0.5) - 0.5) * bold;
    thin = (1.0 - smoothstep(uWide.x * 0.5, uWide.x * 0.5 + px, length(dot_))) * clamp(uWide.x / px, 0.0, 1.0) * uWide.y;
    thick *= step(max(arm.x, arm.y), 2.0) * step(5.0, min(p.x, -p.y));
  }
  float end = uCell.w > 1.5 ? max(edge, max(p.x, -p.y)) : off - 3.0 * uCell.w;
  return max(thin, thick) * mix(1.0, 1.0 - smoothstep(0.0, px, end), uCell.z);
}`,
  colour: `
vec2 at = vShadeAt.xz; float px = max(fwidth(at.x), fwidth(at.y)); float edge = slab(at, uSheet, uEdge.x); float ink = 0.0; float off = slab(at, uField, 0.0);
float mat_ = uCell.z * (1.0 - smoothstep(-px, px, edge));
if (uFar.z > 0.0 && mat_ < 1.0) diffuseColor.rgb *= 1.0 + uFar.z * 0.13 * wood(at);
diffuseColor.rgb = mix(diffuseColor.rgb * (1.0 - 0.5 * uCell.z * smoothstep(6.0, 0.0, edge)), uMat, mat_);
if (uCell.x > 0.0 && (uCell.z < 1.0 || edge < px)) ink = lines(at - uRing.zw, off, edge, px) * smoothstep(${RING_MM * 0.57}, ${RING_MM * 0.57} + px, length(at - uRing.xy));
diffuseColor.rgb = mix(diffuseColor.rgb, uLine, ink);
if (uEdge.y > 0.0) diffuseColor.rgb = mix(diffuseColor.rgb, uLine, uEdge.z * (1.0 - smoothstep(uEdge.y * 0.5, uEdge.y * 0.5 + px, abs(off))));
if (edge < 0.0) { vec2 print = texture2D(uPrint, (at - uSheet.xy) / (2.0 * uSheet.zw) + 0.5).rg; diffuseColor.rgb = mix(mix(diffuseColor.rgb, uInk, print.r), vec3(${new Color("#e85d04").toArray()}), print.g); }`,
  // It ends in the colour behind it, so the floor has no edge. It fades as the camera comes to its
  // plane, and from below only its lines show, faintly, in a pool of the desk's own colour.
  last: `float away = length(at - uSheet.xy) / uFar.x; outgoingLight = mix(uBack, outgoingLight, exp(-uFar.y * away * away));
diffuseColor.a = smoothstep(0.0, 0.13, uHeight);
if (uHeight < 0.0) {
  float near = exp(-1.2 * away * away); ink *= 0.55; float both = ink + 0.4 * near * (1.0 - ink);
  outgoingLight = mix(diffuse, uLine, ink / max(both, 1e-4)); diffuseColor.a = both * near * smoothstep(0.02, 0.24, -uHeight);
}`,
};

/** A rectangle on the floor: its middle, and half its size, in mm. */
type Slab = readonly [x: number, z: number, wide: number, deep: number];

const CLEAR_MM = 20;

/** Where things lie under a build that fills `box`: the sheet that a mat covers, the field of the
 * lines, and the middle of orbe's ring. The field is a whole number of cm and starts as far from the
 * build as the clear strip is wide, so the edges of the build lie on lines. */
export function under({ min, max }: Box, { rim: [side, front, back], ring: [left, up] }: Pick<Print, "rim" | "ring">): { sheet: Slab; field: Slab; ring: readonly [x: number, z: number] } {
  const half = (axis: 0 | 2) => Math.ceil((max[axis] - min[axis] + 2 * CLEAR_MM) / 10) * 5;
  const [wide, deep] = [half(0), half(2)];
  const [x, z] = [min[0] - CLEAR_MM + wide, max[2] + CLEAR_MM - deep];
  return { sheet: [x, z + (front - back) / 2, wide + side, deep + (front + back) / 2], field: [x, z, wide, deep], ring: [x + wide - left, z - deep - up] };
}

/** Draws a print on `canvas`, which covers the sheet: the ink in red and the orange dot in green. */
function draw(canvas: HTMLCanvasElement, { ticks, numbers, angles }: Print, { sheet, field, ring }: ReturnType<typeof under>): void {
  const scale = Math.min(12, 4096 / Math.max(sheet[2], sheet[3]));
  Object.assign(canvas, { width: sheet[2] * 2 * scale, height: sheet[3] * 2 * scale });
  const pen = canvas.getContext("2d");
  if (pen === null) return;
  const [left, right, back, front] = [field[0] - field[2], field[0] + field[2], field[1] - field[3], field[1] + field[3]];
  pen.setTransform(scale, 0, 0, scale, (sheet[2] - sheet[0]) * scale, (sheet[3] - sheet[1]) * scale);
  Object.assign(pen, { strokeStyle: "#f00", fillStyle: "#f00", textAlign: "center" });
  const stroke = (wide: number, strength: number, path: () => void) => {
    Object.assign(pen, { lineWidth: wide, globalAlpha: strength });
    pen.beginPath();
    path();
    pen.stroke();
    pen.globalAlpha = 1;
  };
  const write = (n: number, high: number, x: number, z: number) => {
    // A digit of the page's face is 0.703 of its size high.
    pen.font = `400 ${high / 0.703}px "Schibsted Grotesk", sans-serif`;
    pen.fillText(String(n), x, z + high / 2);
  };
  const [wide, deep] = [right - left, front - back];
  // A side's length, and the point `n` mm along it and `off` mm out.
  type Side = readonly [long: number, point: (n: number, off: number) => [number, number]];
  const sides: readonly Side[] =
    numbers?.from === "ring"
      ? [[wide, (n, off) => [right - n, back - off]], [deep, (n, off) => [right + off, back + n]]]
      : [[wide, (n, off) => [left + n, front + off]], [deep, (n, off) => [left - off, front - n]]];
  for (const [long, point] of sides) {
    if (ticks !== undefined)
      stroke(0.17, ticks, () => {
        for (let n = 0; n <= long; n += 1) {
          pen.moveTo(...point(n, 0));
          pen.lineTo(...point(n, n % 10 === 0 ? 2.6 : n % 5 === 0 ? 1.9 : 1.2));
        }
      });
    if (numbers === undefined) continue;
    const { high, every = 1, from } = numbers;
    for (let n = from === "ring" ? every : 0; n * 10 <= long; n += every) write(n, high, ...point(n * 10, (ticks === undefined ? 1.6 : 3.4) + high * 0.6));
  }
  if (angles !== undefined) {
    const [radius, strength] = angles;
    const way = (turn: number, far: number): [number, number] => [left + Math.cos((turn * Math.PI) / 180) * far, back + Math.sin((turn * Math.PI) / 180) * far];
    stroke(0.16, strength, () => {
      pen.arc(left, back, radius, 0, Math.PI / 2);
      for (let turn = 1; turn < 90; turn += 1) {
        pen.moveTo(...way(turn, turn % 15 === 0 ? 10 : radius - (turn % 5 === 0 ? 2.2 : 1.2)));
        pen.lineTo(...way(turn, radius));
      }
    });
    pen.globalAlpha = strength;
    for (let turn = 15; turn < 90; turn += 15) write(turn, 2, ...way(turn, radius + 3.6));
  }
  // In the ring's own drawing it is 232 wide.
  const unit = RING_MM / 232;
  stroke(32 * unit, 1, () => pen.arc(...ring, 100 * unit, 0, 2 * Math.PI));
  pen.fillStyle = "#0f0";
  pen.beginPath();
  pen.arc(ring[0] + 61.6 * unit, ring[1] - 78.8 * unit, 32 * unit, 0, 2 * Math.PI);
  pen.fill();
}

/** The floor in one plane. Its values are uniforms, so another background compiles nothing. */
export function StageFloor({ boxes, on, shade }: { boxes: readonly Box[]; on: Background; shade: Shade }) {
  const box = useMemo(() => union(boxes), [boxes]);
  const lies = useMemo(() => under(box, on.print), [box, on]);
  const { material, values } = useMemo(() => {
    const material = new MeshLambertMaterial({ dithering: true, transparent: true, side: DoubleSide, forceSinglePass: true });
    const values = {
      /** How high the camera stands over the floor, as {@link heightOver} says. */
      uHeight: { value: 1 },
      uBack: { value: new Color() },
      uMat: { value: new Color() },
      uLine: { value: new Color() },
      uInk: { value: new Color() },
      /** How far the desk reaches, how soon it fades, and its grain. */
      uFar: { value: new Vector3() },
      uSheet: { value: new Vector4() },
      uField: { value: new Vector4() },
      /** A line's cell, how many make a bold one, 1 with a mat, and 1 for crosses or 2 for rings. */
      uCell: { value: new Vector4() },
      uWide: { value: new Vector4() },
      /** The middle of orbe's ring, and the zero of the lines. */
      uRing: { value: new Vector4() },
      /** The mat's corner, and how wide and strong the line around the field is. */
      uEdge: { value: new Vector3() },
      uPrint: { value: null as Texture | null },
    };
    shaded(material, shade, FLOOR, values);
    return { material, values };
  }, [shade]);
  useEffect(() => () => material.dispose(), [material]);
  useFrame(({ camera }) => {
    values.uHeight.value = heightOver(box, camera.position);
  }, 0.5);
  const { sheet, field, ring } = lies;
  const far = Math.max(150, 2 * Math.hypot(sheet[2], sheet[3]));
  useLayoutEffect(() => {
    const { mat, lines, print, desk } = on;
    material.color.set(desk);
    values.uBack.value.set(on.back);
    values.uMat.value.set(mat?.colour ?? desk);
    values.uLine.value.set(lines?.colour ?? desk);
    values.uInk.value.set(print.ink);
    values.uFar.value.set(far, on.fade, on.wood ?? 0);
    values.uSheet.value.set(...sheet);
    values.uField.value.set(...field);
    values.uRing.value.set(...ring, ...(lines?.as === "rings" ? ring : ([field[0] - field[2], field[1] + field[3]] as const)));
    values.uCell.value.set(lines?.cell ?? 0, lines?.bold ?? 1, mat === undefined ? 0 : 1, ["lines", "crosses", "rings"].indexOf(lines?.as ?? "lines"));
    values.uWide.value.set(...(lines?.thin ?? ([0, 0] as const)), ...(lines?.thick ?? ([0, 0] as const)));
    values.uEdge.value.set(mat?.corner ?? 0, ...(mat?.border ?? ([0, 0] as const)));
  }, [far, field, material, on, ring, sheet, values]);
  const invalidate = useThree((state) => state.invalidate);
  const { print } = on;
  useLayoutEffect(() => {
    const canvas = document.createElement("canvas");
    const picture = new CanvasTexture(canvas);
    Object.assign(picture, { format: RGFormat, flipY: false, anisotropy: 8 });
    const again = () => {
      draw(canvas, print, lies);
      picture.needsUpdate = true;
      invalidate();
    };
    again();
    values.uPrint.value = picture;
    // The numbers are in the page's own face, which may come later than the first picture.
    let gone = false;
    if (print.numbers !== undefined)
      void document.fonts?.load('12px "Schibsted Grotesk"', "0123456789").then((faces) => {
        if (!gone && faces.length > 0) again();
      });
    return () => {
      gone = true;
      picture.dispose();
    };
  }, [invalidate, lies, print, values]);
  return (
    <mesh material={material} name="stage-mat" position={[sheet[0], floorOf(box), sheet[1]]} receiveShadow renderOrder={-20} rotation={[-Math.PI / 2, 0, 0]}>
      <planeGeometry args={[far * 8, far * 8]} />
    </mesh>
  );
}
