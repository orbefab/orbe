// The current over the board: which way it goes, how much of it there is, and its numbers, all in
// one view. A style says how the way and the amount are drawn. Every mark is a solid in the
// scene, so a part in front of it covers it, and one that lies just under a surface, such as in a
// wire's black end, shows through as a faint trace. A wire whose current is not known wears three
// still, grey dots, and one with none wears nothing.

import { useFrame, useThree } from "@react-three/fiber";
import { type RefObject, useEffect, useLayoutEffect, useMemo, useState } from "react";
import { Box3, Mesh, type Object3D, Vector3 } from "three";
import { along, type Course, courseOf } from "./current-course";
import { type CurrentStyle, type Flows, type Line, strength } from "./current-flow";
import { FlowTexture, Solids, STYLES, tubePasses, tubesOf, veilOf } from "./current-marks";
import { hiddenAt, type NumberNode, Numbers } from "./current-numbers";
import { tagOf } from "./draw";
import type { FrameMessage, SceneMessage } from "./protocol";

/** How fast the least and the most current go, in mm a second. */
const SLOW_MM_S = 4;
const FAST_MM_S = 60;
/** Nothing moves on by more than this share of its gap in one drawn frame, so it never seems to
 * run backwards on a slow computer. */
const MOST_SHARE = 0.3;
/** An arrow grows in and out over this much of a path's two ends, in mm. */
const FADE_MM = 2.5;
/** How fast a mark follows its current, as a share of the way in a second. */
const FOLLOW = 9;
/** How far from a wire a pointer still reads it, in CSS px. */
const REACH_PX = 11;
const REACH_FINGER_PX = 24;
/** How often a pointer that rests is read again, in ms. */
const LOOK_MS = 200;

/** What the pointer reads, kept out of React as the hover is. */
export interface CurrentRead {
  readonly link: number;
  readonly x: number;
  readonly y: number;
  readonly finger: boolean;
}

const lessMotion = () => typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The height of each breadboard's face in the drawn scene, by its ref. */
function facesOf(root: Object3D, boards: ReadonlySet<string>): Map<string, number> {
  const faces = new Map<string, number>();
  const box = new Box3();
  const own = (object: Object3D) => {
    if (object instanceof Mesh) box.expandByObject(object, true);
    // What stands on the board has a tag of its own.
    for (const child of object.children) if (tagOf(child)?.instance === undefined) own(child);
  };
  root.updateMatrixWorld(true);
  root.traverse((object) => {
    const tag = tagOf(object);
    if (tag?.instance === undefined || !boards.has(tag.ref)) return;
    box.makeEmpty();
    own(object);
    if (!box.isEmpty()) faces.set(tag.ref, box.max.y);
  });
  return faces;
}

const boardsOf = (scene: SceneMessage): Set<string> =>
  new Set((scene.channels.currents ?? []).filter(({ kind }) => kind === "strip" || kind === "leg").map(({ ends }) => (ends[0] as string).split(".")[0] as string));

/** What stands in the scene and can hide a wire. */
const solidsIn = (scene: Object3D) => scene.children.filter((child) => child.name !== "stage-current" && child.name !== "stage-mat" && (child.name === "stage-wires" || child.type === "Group"));

export function CurrentLayer({
  scene,
  flows,
  style,
  frame,
  colour,
  numbers,
  onRead,
}: {
  scene: SceneMessage;
  flows: Flows;
  style: CurrentStyle;
  frame: RefObject<FrameMessage | null>;
  /** The stage's colour, which a style dims the board with. */
  colour: string;
  /** Where the numbers are drawn, one node for each there may be. */
  numbers: RefObject<(NumberNode | null)[]>;
  onRead: (read: CurrentRead | null) => void;
}) {
  const canvas = useThree((state) => state.gl.domElement);
  const world = useThree((state) => state.scene);
  const [course, setCourse] = useState<Course | null>(null);
  useLayoutEffect(() => setCourse(courseOf(scene, facesOf(world, boardsOf(scene)))), [scene, world]);

  const shared = useMemo(() => (course === null ? null : { geometry: tubesOf(course, flows.links), flow: new FlowTexture(course.lines.length), shown: new Float64Array(course.lines.length), strong: new Float64Array(course.lines.length), phases: new Float64Array(course.paths.length) }), [course]);
  useEffect(
    () => () => {
      shared?.geometry.dispose();
      shared?.flow.texture.dispose();
    },
    [shared],
  );
  const still = useMemo(lessMotion, []);
  // Light that stands still hardly says its way, so each drop then has an arrow at its front.
  const pointed = style === "arrows" || (style === "light" && still);
  const parts = useMemo(() => {
    if (course === null || shared === null) return null;
    const { tube, dims, gap } = STYLES[style];
    const arrows = course.paths.reduce((sum, path) => sum + Math.ceil(path.length / gap) + 2, 0);
    return { tubes: tubePasses(shared.geometry, shared.flow, tube), veil: veilOf(colour, dims), arrows: new Solids("arrow", pointed ? arrows : 0), dots: new Solids("dot", course.lines.length * 3) };
  }, [colour, course, pointed, shared, style]);
  useEffect(
    () => () => {
      if (parts === null) return;
      for (const { material } of parts.tubes) material.dispose();
      parts.arrows.dispose();
      parts.dots.dispose();
      parts.veil.geometry.dispose();
      parts.veil.material.dispose();
    },
    [parts],
  );
  const labels = useMemo(() => {
    if (course === null) return null;
    const refs = boardsOf(scene);
    const tops = scene.built.instances.filter(({ path }) => !path.includes("."));
    return new Numbers(course, flows.links, scene.built.boxes.slice(0, scene.built.boxes.length - scene.built.wires.length), new Set(tops.flatMap(({ path }, k) => (refs.has(`@${path}`) ? [k] : []))));
  }, [course, scene]);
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

  const spots = useMemo(() => ({ at: new Vector3(), way: new Vector3(), a: new Vector3(), b: new Vector3() }), []);

  useFrame(({ camera, size, gl }, seconds) => {
    if (course === null || shared === null || parts === null || labels === null) return;
    const { flow, shown, strong, phases } = shared;
    const { at, way, a, b } = spots;
    const { gap: room } = STYLES[style];
    const high = size.height * gl.getPixelRatio();
    for (const { material } of [...parts.tubes, ...parts.arrows.meshes, ...parts.dots.meshes]) (material.uniforms.uHigh as { value: number }).value = high;
    const runs = frame.current?.state !== "paused" && !still;
    const follow = Math.min(1, seconds * FOLLOW);
    parts.arrows.start();
    parts.dots.start();
    for (const [p, path] of course.paths.entries()) {
      // A whole number of arrows or drops, so a short path has one too.
      const gap = style === "arrows" || style === "light" ? path.length / Math.max(1, Math.round(path.length / room)) : room;
      // The whole path is one current, so its first link that has one moves all of it.
      const lead = path.steps.find(({ link }) => ["flows", "bursts"].includes(flows.state(link)));
      const goes = lead === undefined ? 1 : (flows.mean[lead.link] as number) > 0 === lead.ahead ? 1 : -1;
      if (lead !== undefined && runs) {
        const speed = SLOW_MM_S * (FAST_MM_S / SLOW_MM_S) ** strength(flows.mean[lead.link] as number);
        phases[p] = ((phases[p] as number) + Math.min(speed * seconds, gap * MOST_SHARE)) % gap;
      }
      const phase = still ? gap / 2 : (phases[p] as number);
      for (const { link, from, ahead } of path.steps) {
        const line = course.lines[link] as Line;
        if (line.length === 0) continue;
        const state = flows.known ? flows.state(link) : "none";
        const flowing = state === "flows" || state === "bursts";
        const mean = flows.mean[link] as number;
        const target = flowing ? strength(mean) : 0;
        shown[link] = (shown[link] as number) + ((flowing ? 1 : 0) - (shown[link] as number)) * follow;
        if (flowing) strong[link] = (shown[link] as number) < 0.2 ? target : (strong[link] as number) + (target - (strong[link] as number)) * follow;
        flow.set(link, strong[link] as number, shown[link] as number, goes, phase, gap);
        if (state === "splits" || state === "data" || state === "swings") {
          // A strip or a leg on such a net says no more than its wire does.
          if (flows.links[link]?.kind !== "wire") continue;
          for (const side of [-2.8, 0, 2.8]) {
            along(line, line.length / 2 + side, at, way);
            parts.dots.put(at, way, 0.72, 1);
          }
          continue;
        }
        if (!pointed || !flowing) continue;
        // `run` is how far the arrow is from where the current enters the path.
        const start = goes > 0 ? from : path.length - from - line.length;
        for (let n = Math.ceil((start - phase) / gap); n * gap + phase < start + line.length; n += 1) {
          const run = n * gap + phase;
          const grown = Math.min(1, run / FADE_MM, (path.length - run) / FADE_MM) * (shown[link] as number);
          if (grown < 0.08) continue;
          const inside = run - start;
          const forward = ahead === goes > 0;
          along(line, forward ? inside : line.length - inside, at, way);
          if (!forward) way.negate();
          parts.arrows.put(at, way, 0.75 + 0.85 * (strong[link] as number) ** 2, grown);
        }
      }
    }
    flow.sent();
    parts.arrows.end();
    parts.dots.end();

    const solids = solidsIn(world);
    labels.draw(numbers.current, flows, camera, size, solids, canvas, seconds);

    if (pointer.on && performance.now() > pointer.until) Object.assign(pointer, { on: false, moved: true });
    // The camera may move the wires under a pointer that rests.
    if (!pointer.moved && (!pointer.on || performance.now() < pointer.looked + LOOK_MS)) return;
    const moved = pointer.moved;
    pointer.moved = false;
    pointer.looked = performance.now();
    const near: { readonly link: number; readonly far: number; readonly at: Vector3 }[] = [];
    if (pointer.on) {
      const box = canvas.getBoundingClientRect();
      const [px, py] = [pointer.x - box.left, pointer.y - box.top];
      const reach = pointer.finger ? REACH_FINGER_PX : REACH_PX;
      for (const [link, line] of course.lines.entries()) {
        let best = reach;
        let found: Vector3 | undefined;
        for (let n = 0; n < line.points.length - 1; n += 1) {
          a.fromArray(line.points[n] as readonly number[] as number[]).project(camera);
          b.fromArray(line.points[n + 1] as readonly number[] as number[]).project(camera);
          const [ax, ay] = [((a.x + 1) / 2) * size.width, ((1 - a.y) / 2) * size.height];
          const [bx, by] = [((b.x + 1) / 2) * size.width - ax, ((1 - b.y) / 2) * size.height - ay];
          const share = Math.max(0, Math.min(1, ((px - ax) * bx + (py - ay) * by) / Math.max(1e-6, bx * bx + by * by)));
          const far = Math.hypot(px - ax - bx * share, py - ay - by * share);
          if (far >= best) continue;
          best = far;
          found = new Vector3().fromArray(line.points[n] as readonly number[] as number[]).lerp(at.fromArray(line.points[n + 1] as readonly number[] as number[]), share);
        }
        if (found !== undefined) near.push({ link, far: best, at: found });
      }
      near.sort((one, other) => one.far - other.far);
    }
    // A wire behind a part is not under the pointer. One in a black end or a leg's part is.
    const best = near.find((each) => !hiddenAt(each.at, camera, solids, 4))?.link ?? -1;
    if (best === pointer.link && (best === -1 || !moved)) return;
    pointer.link = best;
    onRead(best === -1 ? null : { link: best, x: pointer.x, y: pointer.y, finger: pointer.finger });
  });

  return (
    <group name="stage-current">
      {parts === null ? null : [...parts.tubes, ...parts.arrows.meshes, ...parts.dots.meshes, parts.veil].map((mesh) => <primitive key={mesh.uuid} object={mesh} />)}
    </group>
  );
}
