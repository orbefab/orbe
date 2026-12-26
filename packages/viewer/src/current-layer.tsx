// The current over the board, in one of three looks. Arrows ride along each wire, leg and strip
// that carries some. A map dims the board and draws each path as thick as its current. Numbers
// name the current of each path. A wire whose current is not known wears still, grey dots in all
// three, and one with none wears nothing.

import { useFrame, useThree } from "@react-three/fiber";
import { type RefObject, useEffect, useMemo } from "react";
import {
  Color,
  DoubleSide,
  DynamicDrawUsage,
  Float32BufferAttribute,
  InstancedBufferAttribute,
  InstancedBufferGeometry,
  Mesh,
  PlaneGeometry,
  ShaderMaterial,
  Vector3,
} from "three";
import { amps, type CurrentLook, type Flows, type Line, lineOf, type Path, pathsOf, strength } from "./current-flow";
import type { FrameMessage, SceneMessage, Vec3 } from "./protocol";
import { wireCurve } from "./wire-mesh";

const INK = "#ffd84a";
const RIM = "#14161b";
/** What has no known current. */
const UNKNOWN = "#a9b2c0";

/** The room between two arrows on a path, in mm: moving ones, and still ones on the map. */
const GAP_MM = 9;
const STILL_GAP_MM = 18;
/** How fast the arrows of the least and of the most current go, in mm a second. */
const SLOW_MM_S = 5;
const FAST_MM_S = 42;
/** Arrows never move on by more than this share of their gap in one drawn frame, so they never
 * seem to run backwards on a slow computer. */
const MOST_SHARE = 0.3;
/** An arrow grows in and out over this much of a path's two ends, in mm. */
const FADE_MM = 1.2;
/** How far from a wire a pointer still reads it, in CSS px. */
const REACH_PX = 11;
const REACH_FINGER_PX = 24;
/** How often a pointer that rests is read again, in ms. */
const LOOK_MS = 200;

/** The drawn line of each link, and the paths they make. */
export interface Course {
  readonly lines: readonly Line[];
  readonly paths: readonly Path[];
}

export function courseOf(scene: SceneMessage): Course {
  const links = scene.channels.currents ?? [];
  const lines = links.map((link, k) => {
    const points = scene.built.currents[k] ?? [];
    if (link.kind !== "wire" || points.length < 4) return lineOf(points);
    const bend = wireCurve(points.slice(1, -1)).getSpacedPoints(Math.max(points.length * 4, 32));
    return lineOf([points[0] as Vec3, ...bend.map((at) => at.toArray() as unknown as Vec3), points[points.length - 1] as Vec3]);
  });
  return { lines, paths: pathsOf(links, lines) };
}

const a = new Vector3();
const b = new Vector3();
/** Puts the point `at` mm along `line` in `to`, and which way it goes there in `way`. */
function along(line: Line, at: number, to: Vector3, way: Vector3): void {
  let k = 1;
  while (k < line.at.length - 1 && (line.at[k] as number) < at) k += 1;
  a.fromArray(line.points[k - 1] as readonly number[] as number[]);
  b.fromArray(line.points[k] as readonly number[] as number[]);
  const from = line.at[k - 1] as number;
  const span = (line.at[k] as number) - from;
  way.subVectors(b, a).normalize();
  to.lerpVectors(a, b, span === 0 ? 0 : Math.min(1, Math.max(0, (at - from) / span)));
}

const vertexShader = `
attribute vec3 aAt;
attribute vec3 aWay;
attribute vec2 aSize;
uniform float uHigh;
uniform float uLeast;
uniform float uLift;
varying vec2 vAt;
varying vec2 vHalf;
varying float vPx;
void main() {
  vec4 middle = modelViewMatrix * vec4(aAt, 1.0);
  // The top view draws with no perspective.
  bool deep = projectionMatrix[2][3] != 0.0;
  vec3 eye = deep ? normalize(-middle.xyz) : vec3(0.0, 0.0, 1.0);
  vec3 way = (modelViewMatrix * vec4(aWay, 0.0)).xyz;
  vec3 side = cross(way, eye);
  side = length(side) < 1e-4 ? vec3(1.0, 0.0, 0.0) : normalize(side);
  // Pixels in a millimetre here, so nothing gets too small to see.
  vPx = projectionMatrix[1][1] * uHigh * 0.5 / (deep ? max(-middle.z, 1.0) : 1.0);
  float grow = max(1.0, uLeast / max(aSize.x * vPx, 1e-3));
  vHalf = SHAPE == 0 ? vec2(aSize.x * grow, aSize.y) : aSize * grow;
  float room = (SHAPE == 0 ? vHalf.x : 0.0) + 3.0 / vPx;
  vAt = position.xy * vec2(vHalf.x + 3.0 / vPx, vHalf.y + room);
  vec3 at = middle.xyz + side * vAt.x + way * vAt.y + eye * uLift;
  gl_Position = projectionMatrix * vec4(at, 1.0);
}`;

const fragmentShader = `
varying vec2 vAt;
varying vec2 vHalf;
varying float vPx;
uniform vec3 uColour;
uniform float uOver;
uniform float uShow;

float line(vec2 at, vec2 from, vec2 to) {
  vec2 way = to - from;
  return length(at - from - way * clamp(dot(at - from, way) / dot(way, way), 0.0, 1.0));
}

void main() {
  float far;
#if SHAPE == 0
  // A stroke with round ends.
  far = length(vec2(vAt.x, max(abs(vAt.y) - vHalf.y, 0.0))) - vHalf.x;
#elif SHAPE == 1
  // An arrowhead with a notch in its back.
  vec2 at = vec2(abs(vAt.x), vAt.y);
  vec2 tip = vec2(0.0, vHalf.y);
  vec2 wing = vec2(vHalf.x, -vHalf.y);
  vec2 notch = vec2(0.0, -vHalf.y * 0.45);
  far = min(line(at, tip, wing), line(at, wing, notch));
  vec2 out_ = wing - tip;
  vec2 back = notch - wing;
  bool in_front = out_.x * (at.y - tip.y) - out_.y * (at.x - tip.x) < 0.0;
  bool over_back = back.x * (at.y - wing.y) - back.y * (at.x - wing.x) < 0.0;
  far = in_front && over_back ? -far : far;
#else
  far = length(vAt) - vHalf.x;
#endif
  float ink = 1.0 - smoothstep(-0.6, 0.6, far * vPx - uOver);
  if (ink < 0.01) discard;
  gl_FragColor = vec4(uColour, ink * uShow);
  #include <colorspace_fragment>
}`;

const STROKE = 0;
const ARROW = 1;
const DOT = 2;

interface Style {
  readonly shape: 0 | 1 | 2;
  readonly colour: string;
  /** What stands in front of it hides it. */
  readonly covered: boolean;
  readonly order: number;
  /** Its dark rim, in px. */
  readonly rim: number;
  /** The least half its width measures, in px. */
  readonly least: number;
  readonly show?: number;
}

/** Many flat copies of one shape that face the camera, smooth at any size, over one dark rim. */
class Copies {
  readonly meshes: readonly Mesh<InstancedBufferGeometry, ShaderMaterial>[];
  private readonly geometry = new InstancedBufferGeometry();
  private readonly at: InstancedBufferAttribute;
  private readonly way: InstancedBufferAttribute;
  private readonly size: InstancedBufferAttribute;
  private count = 0;

  constructor(style: Style, private readonly room: number) {
    const many = Math.max(1, room);
    this.at = new InstancedBufferAttribute(new Float32Array(many * 3), 3);
    this.way = new InstancedBufferAttribute(new Float32Array(many * 3), 3);
    this.size = new InstancedBufferAttribute(new Float32Array(many * 2), 2);
    const { geometry } = this;
    geometry.setIndex([0, 1, 2, 2, 1, 3]);
    geometry.setAttribute("position", new Float32BufferAttribute([-1, -1, 0, 1, -1, 0, -1, 1, 0, 1, 1, 0], 3));
    for (const [name, attribute] of [["aAt", this.at], ["aWay", this.way], ["aSize", this.size]] as const) {
      attribute.setUsage(DynamicDrawUsage);
      geometry.setAttribute(name, attribute);
    }
    const passes = style.rim === 0 ? [0] : [style.rim, 0];
    this.meshes = passes.map((over, k) => {
      const material = new ShaderMaterial({
        defines: { SHAPE: style.shape },
        uniforms: {
          uColour: { value: new Color(over > 0 ? RIM : style.colour) },
          uOver: { value: over },
          uShow: { value: (style.show ?? 1) * (over > 0 ? 0.85 : 1) },
          uLeast: { value: style.least },
          // In front of the wire it runs along.
          uLift: { value: style.covered ? 1.1 : 0 },
          uHigh: { value: 1 },
        },
        vertexShader,
        fragmentShader,
        transparent: true,
        depthTest: style.covered,
        depthWrite: false,
        side: DoubleSide,
      });
      const mesh = new Mesh(geometry, material);
      mesh.renderOrder = style.order + k;
      mesh.frustumCulled = false;
      mesh.raycast = () => {};
      return mesh;
    });
  }
  start(high: number): void {
    this.count = 0;
    for (const { material } of this.meshes) (material.uniforms.uHigh as { value: number }).value = high;
  }
  /** A copy with its middle at `at`, pointing along `way`, half `wide` by half `long` in mm. */
  put(at: Vector3, way: Vector3, wide: number, long: number): void {
    if (this.count >= this.room) return;
    at.toArray(this.at.array, this.count * 3);
    way.toArray(this.way.array, this.count * 3);
    this.size.setXY(this.count, wide, long);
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

/** A sheet over the whole picture in the stage's colour, which dims the board under the map. */
function veil(colour: string): Mesh {
  const mesh = new Mesh(
    new PlaneGeometry(2, 2),
    new ShaderMaterial({
      uniforms: { uColour: { value: new Color(colour) } },
      vertexShader: "void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }",
      fragmentShader: "uniform vec3 uColour; void main() { gl_FragColor = vec4(uColour, 0.66);\n#include <colorspace_fragment>\n}",
      transparent: true,
      depthTest: false,
      depthWrite: false,
    }),
  );
  mesh.frustumCulled = false;
  mesh.renderOrder = 20;
  mesh.raycast = () => {};
  return mesh;
}

/** What the pointer reads, kept out of React as the hover is. */
export interface CurrentRead {
  readonly link: number;
  readonly x: number;
  readonly y: number;
  readonly finger: boolean;
}

/** Where an amount on the board stands, as `current-tags.tsx` draws it. */
export type Tags = Map<number, HTMLElement>;

const lessMotion = () => typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The links of a path that say something, in the state of its first. A path is one current. */
const partOf = (course: Course, path: Path) => path.steps.filter(({ link }) => (course.lines[link]?.length ?? 0) > 0);

/** The paths that wear a number, and where along them it stands: the longest link of each. */
export function tagged(scene: SceneMessage, course: Course): { readonly path: number; readonly link: number; readonly at: Vec3 }[] {
  const links = scene.channels.currents ?? [];
  const tags: { path: number; link: number; at: Vec3 }[] = [];
  for (const [k, path] of course.paths.entries()) {
    const wires = path.steps.filter(({ link }) => links[link]?.kind === "wire");
    const pool = wires.length > 0 ? wires : path.steps;
    if (wires.length === 0 && path.length < 9) continue;
    const longest = pool.reduce((best, step) => ((course.lines[step.link]?.length ?? 0) > (course.lines[best.link]?.length ?? 0) ? step : best), pool[0] as Path["steps"][number]);
    const line = course.lines[longest.link] as Line;
    const at = new Vector3();
    along(line, line.length / 2, at, new Vector3());
    tags.push({ path: k, link: longest.link, at: at.toArray() as unknown as Vec3 });
  }
  return tags;
}

/** Half the width of a line of the map, in mm. */
const mapWide = (strong: number) => 0.2 + strong * strong * 1.1;

const copies = (parts: Readonly<Record<string, unknown>>) => Object.values(parts).filter((part) => part instanceof Copies);

export function CurrentLayer({
  scene,
  course,
  flows,
  look,
  frame,
  colour,
  tags,
  onRead,
}: {
  scene: SceneMessage;
  course: Course;
  flows: Flows;
  look: CurrentLook;
  frame: RefObject<FrameMessage | null>;
  /** The stage's colour, which dims the board under the map. */
  colour: string;
  tags: Tags;
  onRead: (read: CurrentRead | null) => void;
}) {
  const canvas = useThree((state) => state.gl.domElement);
  const parts = useMemo(() => {
    const total = course.paths.reduce((sum, path) => sum + Math.ceil(path.length / GAP_MM) + 1, 0);
    const pieces = course.lines.reduce((sum, line) => sum + line.points.length, 0);
    return {
      // On a wire an arrow goes behind what stands in front of it. In a strip or a leg, which the
      // board and the part hide, it shows through.
      open: new Copies({ shape: ARROW, colour: INK, covered: true, order: 34, rim: 1.4, least: 3.4 }, total),
      through: new Copies({ shape: ARROW, colour: INK, covered: false, order: 36, rim: 1.4, least: 3.2 }, total),
      idle: new Copies({ shape: STROKE, colour: "#7b8494", covered: false, order: 22, rim: 0, least: 0.5, show: 0.55 }, pieces),
      rods: new Copies({ shape: STROKE, colour: INK, covered: false, order: 24, rim: 1.2, least: 0.6 }, pieces),
      thin: new Copies({ shape: STROKE, colour: INK, covered: false, order: 30, rim: 0.9, least: 0.55, show: 0.9 }, pieces),
      heads: new Copies({ shape: ARROW, colour: RIM, covered: false, order: 36, rim: 0, least: 3.4 }, total),
      dots: new Copies({ shape: DOT, colour: UNKNOWN, covered: false, order: 38, rim: 1.2, least: 2 }, course.lines.length * 3),
      veil: veil(colour),
    };
  }, [colour, course]);
  useEffect(
    () => () => {
      for (const part of copies(parts)) part.dispose();
      parts.veil.geometry.dispose();
      (parts.veil.material as ShaderMaterial).dispose();
    },
    [parts],
  );
  const phases = useMemo(() => new Float64Array(course.paths.length), [course]);
  const places = useMemo(() => tagged(scene, course), [scene, course]);
  const still = useMemo(lessMotion, []);
  const pointer = useMemo(() => ({ x: 0, y: 0, on: false, moved: false, finger: false, link: -1, until: 0, looked: 0 }), []);

  useEffect(() => {
    const move = (event: PointerEvent) => {
      if (event.pointerType === "touch" && event.type === "pointermove") return;
      const finger = event.pointerType === "touch";
      Object.assign(pointer, { x: event.clientX, y: event.clientY, on: event.buttons === 0 || finger, moved: true, finger, until: finger ? performance.now() + 4000 : Infinity });
    };
    const leave = (event: PointerEvent) => {
      if (event.pointerType !== "touch") Object.assign(pointer, { on: false, moved: true });
    };
    canvas.addEventListener("pointermove", move);
    canvas.addEventListener("pointerdown", move);
    canvas.addEventListener("pointerleave", leave);
    return () => {
      canvas.removeEventListener("pointermove", move);
      canvas.removeEventListener("pointerdown", move);
      canvas.removeEventListener("pointerleave", leave);
      onRead(null);
    };
  }, [canvas, onRead, pointer]);

  const at = useMemo(() => new Vector3(), []);
  const way = useMemo(() => new Vector3(), []);

  useFrame(({ camera, size, gl }, seconds) => {
    const { open, through, rods, idle, thin, heads, dots } = parts;
    const links = flows.links;
    const map = look === "map";
    const runs = frame.current?.state !== "paused" && !still && look === "arrows";
    for (const part of copies(parts)) part.start(size.height * gl.getPixelRatio());
    /** Lays a rod along each piece of link `k`. */
    const lay = (into: Copies, k: number, radius: number) => {
      const { points } = course.lines[k] as Line;
      for (let n = 1; n < points.length; n += 1) {
        a.fromArray(points[n - 1] as readonly number[] as number[]);
        b.fromArray(points[n] as readonly number[] as number[]);
        way.subVectors(b, a);
        const length = way.length();
        if (length < 1e-3) continue;
        into.put(at.addVectors(a, b).multiplyScalar(0.5), way.divideScalar(length), radius, length / 2);
      }
    };
    if (flows.known && look !== "numbers") {
      for (const [p, path] of course.paths.entries()) {
        for (const step of partOf(course, path)) {
          const state = flows.state(step.link);
          const kind = links[step.link]?.kind;
          const line = course.lines[step.link] as Line;
          if (state === "splits" || state === "data" || state === "swings") {
            // A strip or a leg on such a net says no more than its wire does.
            if (map) lay(idle, step.link, 0.12);
            if (kind !== "wire" && state !== "splits") continue;
            for (const side of kind === "wire" ? [-2.6, 0, 2.6] : [0]) {
              along(line, line.length / 2 + side, at, way);
              dots.put(at, way, 0.7, 0.7);
            }
            continue;
          }
          if (state === "none") {
            if (map) lay(idle, step.link, 0.12);
            continue;
          }
          const mean = flows.mean[step.link] as number;
          const strong = strength(mean);
          if (map) lay(rods, step.link, mapWide(strong));
          else if (kind !== "wire") lay(thin, step.link, 0.12 + strong * 0.12);
          const ahead = mean > 0 === step.ahead;
          const gap = map ? STILL_GAP_MM : GAP_MM;
          const phase = map || !runs && still ? gap / 2 : (((phases[p] as number) % gap) + gap) % gap;
          const wide = map ? mapWide(strong) * 0.72 : 0.65 + strong * 0.75;
          const first = Math.ceil((step.from - phase) / gap);
          for (let n = first; n * gap + phase < step.from + line.length; n += 1) {
            const along_mm = n * gap + phase;
            const inside = along_mm - step.from;
            const fade = Math.min(1, along_mm / FADE_MM, (path.length - along_mm) / FADE_MM);
            if (fade <= 0.05) continue;
            along(line, step.ahead ? inside : line.length - inside, at, way);
            if (!step.ahead) way.negate();
            if (!ahead) way.negate();
            (map ? heads : kind === "wire" ? open : through).put(at, way, wide * fade, wide * fade * 1.15);
          }
        }
        // The whole path is one current, so its first link that has one moves the arrows of all.
        const lead = path.steps.find(({ link }) => ["flows", "bursts"].includes(flows.state(link)));
        if (lead !== undefined && runs) {
          const mean = flows.mean[lead.link] as number;
          const speed = SLOW_MM_S + (FAST_MM_S - SLOW_MM_S) * strength(mean);
          const moved = Math.min(speed * seconds, GAP_MM * MOST_SHARE);
          phases[p] = ((phases[p] as number) + (mean > 0 === lead.ahead ? moved : -moved)) % GAP_MM;
        }
      }
    }
    for (const part of copies(parts)) part.end();
    parts.veil.visible = map;

    const taken: { x: number; y: number; w: number; h: number }[] = [];
    // The strongest place first, so where two would cover each other the stronger one stays.
    const order = look === "numbers" ? [...places].sort((one, other) => Math.abs(flows.mean[other.link] ?? 0) - Math.abs(flows.mean[one.link] ?? 0)) : [];
    for (const { link, path, at: place } of order) {
      const node = tags.get(path);
      if (node === undefined) continue;
      const state = flows.known ? flows.state(link) : "none";
      at.fromArray(place as readonly number[] as number[]).project(camera);
      if (state === "none" || state === "swings" || at.z > 1) {
        node.style.visibility = "hidden";
        continue;
      }
      const [x, y] = [((at.x + 1) / 2) * size.width, ((1 - at.y) / 2) * size.height];
      const text = node.lastElementChild as HTMLElement;
      const arrow = node.firstElementChild as HTMLElement;
      const mean = flows.mean[link] as number;
      const says = state === "data" ? "data" : state === "splits" ? "unknown" : amps(mean);
      if (text.textContent !== says) text.textContent = says;
      const moving = state === "flows" || state === "bursts";
      arrow.style.display = moving ? "" : "none";
      if (moving) {
        const line = course.lines[link] as Line;
        along(line, line.length / 2 + (mean > 0 ? 2 : -2), at, way);
        at.project(camera);
        const angle = Math.atan2(((1 - at.y) / 2) * size.height - y, ((at.x + 1) / 2) * size.width - x);
        arrow.style.transform = `rotate(${angle}rad)`;
      }
      const [w, h] = [node.offsetWidth, node.offsetHeight];
      const box = { x: x - w / 2, y: y - h / 2, w, h };
      const free = [0, 1, -1, 2, -2].map((n) => ({ ...box, y: box.y + n * (h + 3) })).find((one) => taken.every((other) => one.x + w + 3 < other.x || other.x + other.w + 3 < one.x || one.y + h + 2 < other.y || other.y + other.h + 2 < one.y));
      if (free === undefined) {
        node.style.visibility = "hidden";
        continue;
      }
      taken.push(free);
      node.style.transform = `translate(${free.x}px, ${free.y}px)`;
      node.style.opacity = moving ? "1" : "0.75";
      node.style.visibility = "visible";
    }

    if (pointer.on && performance.now() > pointer.until) Object.assign(pointer, { on: false, moved: true });
    // The camera may move the wires under a pointer that rests.
    if (!pointer.moved && (!pointer.on || performance.now() < pointer.looked + LOOK_MS)) return;
    const moved = pointer.moved;
    pointer.moved = false;
    pointer.looked = performance.now();
    let best = -1;
    if (pointer.on) {
      const box = canvas.getBoundingClientRect();
      const [px, py] = [pointer.x - box.left, pointer.y - box.top];
      let near = pointer.finger ? REACH_FINGER_PX : REACH_PX;
      for (const [k, line] of course.lines.entries()) {
        for (let n = 0; n < line.points.length - 1; n += 1) {
          a.fromArray(line.points[n] as readonly number[] as number[]).project(camera);
          b.fromArray(line.points[n + 1] as readonly number[] as number[]).project(camera);
          const [ax, ay] = [((a.x + 1) / 2) * size.width, ((1 - a.y) / 2) * size.height];
          const [bx, by] = [((b.x + 1) / 2) * size.width - ax, ((1 - b.y) / 2) * size.height - ay];
          const share = Math.max(0, Math.min(1, ((px - ax) * bx + (py - ay) * by) / Math.max(1e-6, bx * bx + by * by)));
          const far = Math.hypot(px - ax - bx * share, py - ay - by * share);
          if (far < near) [near, best] = [far, k];
        }
      }
    }
    if (best === pointer.link && (best === -1 || !moved)) return;
    pointer.link = best;
    onRead(best === -1 ? null : { link: best, x: pointer.x, y: pointer.y, finger: pointer.finger });
  });

  return (
    <group name="stage-current">
      {copies(parts).flatMap(({ meshes }) => meshes.map((mesh) => <primitive key={mesh.uuid} object={mesh} />))}
      <primitive object={parts.veil} />
    </group>
  );
}
