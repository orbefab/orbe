// The current over the board: which way it goes, how much of it there is, and its numbers, all in
// one view. Arrows run along each path, and a quiet light shows the whole path at a glance. A wire
// whose current is not known wears three still, grey dots, and one with none wears nothing.

import { useFrame, useThree } from "@react-three/fiber";
import { type RefObject, useEffect, useMemo } from "react";
import { type Camera, type Object3D, PerspectiveCamera, Vector3 } from "three";
import { along, boardsOf, courseOf } from "./current-course";
import { type Flows, type Line, strength } from "./current-flow";
import { Light, Solids } from "./current-marks";
import { hiddenAt, type NumberNode, Numbers, pixel } from "./current-numbers";
import { CLICK_PX } from "./drag";
import type { FrameMessage, SceneMessage, Vec3 } from "./protocol";

/** How fast the least and the most current go, in mm a second. */
const SLOW_MM_S = 4;
const FAST_MM_S = 60;
/** Nothing moves on by more than this share of its gap in one drawn frame, so it never seems to
 * run backwards on a slow computer. */
const MOST_SHARE = 0.3;
/** How far apart the arrows run, in mm. */
const GAP_MM = 24;
/** An arrow grows in and out over this much of a path's two ends, in mm. */
const FADE_MM = 2.5;
/** A path this short in the picture, in CSS px, wears no arrow, and one twice as long whole ones. So
 * a board seen from far away shows its long wires' way and keeps its short ones clear. */
const SHORT_PX = 9;
/** How fast a mark follows its current, as a share of the way in a second. */
const FOLLOW = 9;
/** How far from a wire a pointer still reads it, in CSS px. */
const REACH_PX = 11;
const REACH_FINGER_PX = 18;

/** The link a person points at or has tapped, and where. */
export interface CurrentRead {
  readonly link: number;
  readonly x: number;
  readonly y: number;
  readonly finger: boolean;
}

/** What stands in the scene and can hide a wire. */
const solidsIn = (scene: Object3D) => scene.children.filter(({ type, name }) => type === "Group" && name !== "stage-current" && name !== "marks");

/** The link that shows nearest to `x`, `y` in the picture, or -1 with none within `reach` px. */
function linkAt(lines: readonly Line[], [x, y]: readonly [number, number], reach: number, camera: Camera, size: { readonly width: number; readonly height: number }, solids: Object3D[]): number {
  const near = lines.flatMap(({ points }, link) => {
    const places = points.map((at) => pixel(new Vector3(...at), camera, size));
    let best = { link, far: reach, at: new Vector3() };
    for (let n = 1; n < places.length; n += 1) {
      const [[ax, ay], [bx, by]] = [places[n - 1], places[n]] as [[number, number], [number, number]];
      const [dx, dy] = [bx - ax, by - ay];
      const share = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / Math.max(1e-6, dx * dx + dy * dy)));
      const far = Math.hypot(x - ax - dx * share, y - ay - dy * share);
      if (far < best.far) best = { link, far, at: new Vector3(...(points[n - 1] as Vec3)).lerp(new Vector3(...(points[n] as Vec3)), share) };
    }
    return best.far < reach ? [best] : [];
  });
  // A wire behind a part is not under the pointer. One in a black end or a leg's part is.
  return near.sort((one, other) => one.far - other.far).find(({ at }) => !hiddenAt(at, camera, solids, 4))?.link ?? -1;
}

export function CurrentLayer({
  scene,
  flows,
  frame,
  numbers,
  onRead,
}: {
  scene: SceneMessage;
  flows: Flows;
  frame: RefObject<FrameMessage | null>;
  /** Where the numbers are drawn, one node for each there may be. */
  numbers: RefObject<(NumberNode | null)[]>;
  onRead: (read: CurrentRead | null) => void;
}) {
  const { get, invalidate } = useThree();
  const drawn = useMemo(() => {
    const course = courseOf(scene, flows.links);
    const boards = boardsOf(flows.links);
    const tops = scene.built.instances.filter(({ path }) => !path.includes("."));
    return {
      course,
      light: new Light(course, flows.links),
      arrows: new Solids("arrow", course.paths.reduce((sum, path) => sum + Math.ceil(path.length / GAP_MM) + 2, 0)),
      dots: new Solids("dot", course.lines.length * 3),
      numbers: new Numbers(course, flows, scene.built.boxes.slice(0, tops.length), new Set(tops.flatMap(({ path }, k) => (boards.has(`@${path}`) ? [k] : [])))),
      shown: new Float64Array(course.lines.length),
      strong: new Float64Array(course.lines.length),
      phases: new Float64Array(course.paths.length),
    };
  }, [flows, scene]);
  const meshes = [drawn.light, drawn.arrows, drawn.dots].flatMap((each) => each.meshes);
  useEffect(() => () => [drawn.light, drawn.arrows, drawn.dots].forEach((each) => each.dispose()), [drawn]);
  const less = useMemo(() => window.matchMedia("(prefers-reduced-motion: reduce)"), []);
  /** The arrows move along: the session runs, and the person did not ask for less motion. */
  const runs = () => !less.matches && (frame.current?.state === "playing" || frame.current?.state === "stepping");

  // The session moves on without a draw, so a change asks for one. A session that starts or stops
  // asks by itself.
  useEffect(() => {
    let changes = -1;
    flows.taken = () => {
      if (flows.changes !== changes) invalidate();
      changes = flows.changes;
    };
    return () => {
      flows.taken = null;
    };
  }, [flows, invalidate]);

  // A mouse reads what it is over. A finger reads what it taps, until it lands again.
  useEffect(() => {
    const canvas = get().gl.domElement;
    let down: PointerEvent | null = null;
    const read = (event: PointerEvent) => {
      const { camera, size, scene: stage } = get();
      const box = canvas.getBoundingClientRect();
      const finger = event.pointerType === "touch";
      const { clientX: x, clientY: y } = event;
      const link = linkAt(drawn.course.lines, [x - box.left, y - box.top], finger ? REACH_FINGER_PX : REACH_PX, camera, size, solidsIn(stage));
      onRead(link === -1 ? null : { link, x, y, finger });
    };
    const on = {
      pointermove: (event: PointerEvent) => {
        if (event.pointerType !== "touch" && event.buttons === 0) read(event);
      },
      pointerdown: (event: PointerEvent) => {
        down = event;
        if (event.pointerType === "touch") onRead(null);
      },
      pointerup: (event: PointerEvent) => {
        const from = down;
        if (event.pointerType === "touch" && from?.pointerId === event.pointerId && Math.hypot(event.clientX - from.clientX, event.clientY - from.clientY) <= CLICK_PX) read(event);
      },
      pointerleave: (event: PointerEvent) => {
        if (event.pointerType !== "touch") onRead(null);
      },
    };
    for (const [kind, listener] of Object.entries(on)) canvas.addEventListener(kind, listener as EventListener);
    return () => {
      for (const [kind, listener] of Object.entries(on)) canvas.removeEventListener(kind, listener as EventListener);
      onRead(null);
    };
  }, [drawn, get, onRead]);

  useFrame(({ camera, size, gl, scene: stage }, seconds) => {
    const { course, light, arrows, dots, shown, strong, phases } = drawn;
    const [at, way] = [new Vector3(), new Vector3()];
    for (const { material } of meshes) {
      Object.assign(material.uniforms.uDense as object, { value: gl.getPixelRatio() });
      Object.assign(material.uniforms.uHigh as object, { value: size.height * gl.getPixelRatio() });
    }
    const moves = runs();
    let busy = false;
    const follow = Math.min(1, seconds * FOLLOW);
    /** One step from `now` toward `to`, which lands once it is near. */
    const toward = (now: number, to: number) => {
      if (Math.abs(to - now) < 0.01) return to;
      busy = true;
      return now + (to - now) * follow;
    };
    arrows.start();
    dots.start();
    for (const [p, path] of course.paths.entries()) {
      // A whole number of arrows, so a short path has one too.
      const gap = path.length / Math.max(1, Math.round(path.length / GAP_MM));
      // The whole path is one current, so its first link that has one moves all of it.
      const lead = path.steps.find(({ link }) => flows.runs(link));
      const goes = lead === undefined || (flows.mean[lead.link] as number) > 0 === lead.ahead;
      if (lead !== undefined && moves) {
        const speed = SLOW_MM_S * (FAST_MM_S / SLOW_MM_S) ** strength(flows.mean[lead.link] as number);
        phases[p] = ((phases[p] as number) + Math.min(speed * seconds, gap * MOST_SHARE)) % gap;
        busy = true;
      }
      const first = course.lines[path.steps[0]?.link ?? 0]?.points[0] ?? [0, 0, 0];
      const far = camera instanceof PerspectiveCamera ? camera.position.distanceTo(at.set(...first)) : 1;
      const long = (path.length * (camera.projectionMatrix.elements[5] as number) * size.height) / 2 / far;
      const clear = Math.max(0, Math.min(1, long / SHORT_PX - 1));
      const phase = less.matches ? gap / 2 : (phases[p] as number);
      for (const { link, from, ahead } of path.steps) {
        const line = course.lines[link] as Line;
        if (line.length === 0) continue;
        const state = flows.state(link);
        const flowing = flows.runs(link);
        shown[link] = toward(shown[link] as number, flowing ? 1 : 0);
        if (flowing) {
          const to = strength(flows.mean[link] as number);
          strong[link] = (shown[link] as number) < 0.2 ? to : toward(strong[link] as number, to);
        }
        light.set(link, strong[link] as number, shown[link] as number);
        // A strip or a leg with no number says no more than its wire does.
        if (!flowing && state !== "none" && flows.links[link]?.kind === "wire") {
          for (const side of [-2.8, 0, 2.8]) {
            along(line, line.length / 2 + side, at, way);
            dots.put(at, way, 0.72, 1);
          }
        }
        if (!flowing) continue;
        // `run` is how far the arrow is from where the current enters the path.
        const start = goes ? from : path.length - from - line.length;
        for (let n = Math.ceil((start - phase) / gap); n * gap + phase < start + line.length; n += 1) {
          const run = n * gap + phase;
          const grown = Math.min(1, run / FADE_MM, (path.length - run) / FADE_MM) * (shown[link] as number) * clear;
          if (grown < 0.08) continue;
          const forward = ahead === goes;
          along(line, forward ? run - start : line.length - run + start, at, way);
          if (!forward) way.negate();
          arrows.put(at, way, 0.75 + 0.85 * (strong[link] as number) ** 2, grown);
        }
      }
    }
    light.end();
    arrows.end();
    dots.end();
    const settling = drawn.numbers.draw(numbers.current, camera, size, () => solidsIn(stage), gl.domElement, seconds);
    if (busy || settling) invalidate();
  });

  return (
    <group name="stage-current">
      {meshes.map((mesh) => (
        <primitive key={mesh.uuid} object={mesh} />
      ))}
    </group>
  );
}
