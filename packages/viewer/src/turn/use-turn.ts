// The camera's side of turning the view: it swings to a side, spends what the marker and the keys
// ask for as OrbitControls spends a drag, and fits the lens to the height. The rig frames the scene
// and calls this for the rest.
import { useFrame, useThree } from "@react-three/fiber";
import { type RefObject, useEffect, useRef } from "react";
import { Matrix4, type PerspectiveCamera, Raycaster, Spherical, Vector2, Vector3 } from "three";
import { type Box, MIN_DISTANCE_MM } from "../camera-frame";
import type { OrbitControlsImpl } from "../camera-rig";
import { closer, eyeOf, fovAt, type Place, sideAt, SIDES, type Stand, standFor, stretch, swingAt, swingTime } from "./sides";
import type { Turn } from "./turn";

/** What was asked of the camera and not yet done. The frame loop spends it. */
interface Ask {
  theta: number;
  phi: number;
  /** The logarithm of the zoom, so equal steps look equal. */
  near: number;
  readonly shift: Vector3;
}

const clear = (ask: Ask) => {
  ask.theta = 0;
  ask.phi = 0;
  ask.near = 0;
  ask.shift.set(0, 0, 0);
};
const idle = (ask: Ask) => ask.theta === 0 && ask.phi === 0 && ask.near === 0 && ask.shift.lengthSq() === 0;

const offset = new Vector3();
const orbit = new Spherical();
const axis = new Vector3();
const ray = new Raycaster();
const at = new Vector2();
const rotation = new Matrix4();

/** Where the camera stands now. */
export function standOf(camera: PerspectiveCamera, target: Vector3): Stand {
  orbit.setFromVector3(offset.copy(camera.position).sub(target));
  return { polar: orbit.phi, azimuth: orbit.theta, distance: orbit.radius, target: target.clone() };
}

/** Puts the camera on `stand`, with the lens for it. */
export function place(camera: PerspectiveCamera, target: Vector3, stand: Stand): void {
  target.copy(stand.target);
  camera.position.copy(eyeOf(stand));
  camera.fov = fovAt(stand.polar);
  camera.updateProjectionMatrix();
  camera.lookAt(target);
}

/** Ends what a drag left to ease out, so it does not pull at the camera on its way. */
export function settle(controls: OrbitControlsImpl): void {
  const damping = controls.enableDamping;
  controls.enableDamping = false;
  controls.update();
  controls.enableDamping = damping;
}

/** The same distance and the same middle as when the build was framed, so nobody zoomed or moved. */
const whole = (now: Stand, framed: Stand) =>
  now.target.distanceTo(framed.target) < 0.01 && Math.abs(now.distance / stretch(now.polar) / (framed.distance / stretch(framed.polar)) - 1) < 1e-3;
const same = (a: Stand, b: Stand) => eyeOf(a).distanceTo(eyeOf(b)) < 1e-2 && a.target.distanceTo(b.target) < 1e-2;

export interface TurnRig {
  /** Where the camera last framed the build, and from which place, or null before the first time. */
  readonly framed: RefObject<{ readonly stand: Stand; readonly place: Place } | null>;
  /** Nobody has moved the camera since. */
  still(): boolean;
  /** Puts the camera where it frames the build from `place`, at once. */
  frame(place: Place): void;
  /** Keeps the way a person left the camera, and scales its distance for a canvas of a new size. */
  refit(): void;
}

export function useTurn({
  camera,
  controls,
  boxes,
  turn,
  onSwing,
}: {
  camera: PerspectiveCamera | null;
  controls: OrbitControlsImpl | null;
  boxes: readonly Box[] | null;
  turn: Turn | undefined;
  /** A swing to `stand` begins, so the picture can find its room on the way. */
  onSwing: (stand: Stand) => void;
}): TurnRig {
  const get = useThree((state) => state.get);
  const invalidate = useThree((state) => state.invalidate);
  const ask = useRef<Ask>({ theta: 0, phi: 0, near: 0, shift: new Vector3() }).current;
  const framed = useRef<{ readonly stand: Stand; readonly place: Place } | null>(null);
  const swing = useRef<{ from: Stand; to: Stand; since: number; framing: Place | null } | null>(null);
  /** Where the view was before it went to a side. */
  const before = useRef<{ side: Place; stand: Stand } | null>(null);

  const frame = (to: Place) => {
    if (camera === null || controls === null || boxes === null) return;
    swing.current = null;
    clear(ask);
    settle(controls);
    const stand = standFor(to, boxes, get().size);
    controls.maxDistance = Number.POSITIVE_INFINITY;
    controls.minDistance = 0;
    place(camera, controls.target, stand);
    settle(controls);
    framed.current = { stand, place: to };
    invalidate();
  };
  const refit = () => {
    if (camera === null || controls === null || boxes === null || framed.current === null) return;
    const { stand: was, place: from } = framed.current;
    const stand = standFor(from, boxes, get().size);
    controls.maxDistance = Number.POSITIVE_INFINITY;
    settle(controls);
    camera.position.sub(controls.target).multiplyScalar(stand.distance / was.distance).add(controls.target);
    settle(controls);
    framed.current = { stand, place: from };
  };
  const still = () => {
    if (camera === null || controls === null || framed.current === null) return false;
    return same(standOf(camera, controls.target), framed.current.stand);
  };
  const latest = useRef({ frame, onSwing });
  latest.current = { frame, onSwing };

  useEffect(() => {
    if (turn === undefined || camera === null || controls === null || boxes === null) return;
    const stop = () => {
      swing.current = null;
    };
    const swingTo = (to: Stand, framing: Place | null) => {
      const from = standOf(camera, controls.target);
      clear(ask);
      settle(controls);
      const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      swing.current = { from, to, since: calm ? Number.NEGATIVE_INFINITY : performance.now(), framing };
      latest.current.onSwing(to);
      invalidate();
    };
    turn.attach({
      turn(left, up) {
        stop();
        ask.theta -= left;
        ask.phi -= up;
        invalidate();
      },
      move(x, y) {
        stop();
        const seen = 2 * camera.position.distanceTo(controls.target) * Math.tan((camera.fov * Math.PI) / 360);
        camera.updateMatrix();
        ask.shift.addScaledVector(axis.setFromMatrixColumn(camera.matrix, 0), -x * seen);
        ask.shift.addScaledVector(axis.setFromMatrixColumn(camera.matrix, 1), y * seen);
        invalidate();
      },
      zoom(by) {
        stop();
        ask.near += Math.log(by);
        invalidate();
      },
      go(to) {
        // A second press on its way there means there.
        const now = swing.current?.to ?? standOf(camera, controls.target);
        const { size } = get();
        if (to === "home") return swingTo(standFor(to, boxes, size), to);
        if (sideAt(now.polar, now.azimuth) === to) {
          const back = before.current?.side === to ? before.current.stand : null;
          if (back === null) return swingTo(standFor("home", boxes, size), "home");
          return swingTo(back, framed.current !== null && same(back, standFor("home", boxes, size)) ? "home" : null);
        }
        before.current = { side: to, stand: now };
        // The whole build stays whole, and a person who came close to a part stays with it.
        const fits = framed.current === null || whole(now, framed.current.stand);
        const { polar, azimuth } = SIDES[to];
        if (fits) swingTo(standFor(to, boxes, size), to);
        else swingTo({ polar, azimuth, target: now.target, distance: (now.distance / stretch(now.polar)) * stretch(polar) }, null);
      },
      closer(clientX, clientY) {
        const { gl, scene, size } = get();
        const box = gl.domElement.getBoundingClientRect();
        ray.setFromCamera(at.set(((clientX - box.left) / box.width) * 2 - 1, 1 - ((clientY - box.top) / box.height) * 2), camera);
        const now = swing.current?.to ?? standOf(camera, controls.target);
        // The build alone, not the desk around it, which has no end.
        const spot = ray.intersectObjects(scene.children, true).find(({ point }) => boxes.some(({ min, max }) => point.toArray().every((value, k) => value > (min[k] ?? 0) - 0.4 && value < (max[k] ?? 0) + 0.4)))?.point;
        if (spot === undefined && now.distance >= standFor(now, boxes, size).distance / 1.5) return;
        swingTo(closer(now, spot ?? now.target, boxes, size), null);
      },
    });
    // A hand on the view stops the swing where it is.
    const element = controls.domElement as HTMLElement | undefined;
    element?.addEventListener("pointerdown", stop, { capture: true });
    element?.addEventListener("wheel", stop, { capture: true, passive: true });
    return () => {
      turn.attach(null);
      element?.removeEventListener("pointerdown", stop, { capture: true });
      element?.removeEventListener("wheel", stop, { capture: true });
    };
  }, [ask, boxes, camera, controls, get, invalidate, turn]);

  // Before the controls' own update, which then clamps the camera and eases any drag as well.
  // After redraw.tsx, which takes a next frame asked for before it as its own repeat and drops it.
  useFrame(() => {
    if (camera === null || controls === null || boxes === null) return;
    const now = swing.current;
    if (now !== null) {
      const share = Math.min(1, (performance.now() - now.since) / (swingTime(now.from, now.to) * 1000));
      settle(controls);
      place(camera, controls.target, share === 1 ? now.to : swingAt(now.from, now.to, share));
      if (share === 1) {
        swing.current = null;
        if (now.framing !== null) framed.current = { stand: now.to, place: now.framing };
      }
      invalidate();
      return;
    }
    if (idle(ask)) return;
    // The last of it goes at once, when it is under a tenth of a pixel.
    const rests = Math.max(Math.abs(ask.theta), Math.abs(ask.phi), Math.abs(ask.near), ask.shift.length() / camera.position.distanceTo(controls.target)) < 1e-4;
    const share = controls.enableDamping && !rests ? (controls.dampingFactor ?? 1) : 1;
    orbit.setFromVector3(offset.copy(camera.position).sub(controls.target));
    orbit.theta += ask.theta * share;
    orbit.phi = Math.max(controls.minPolarAngle, Math.min(controls.maxPolarAngle, orbit.phi + ask.phi * share));
    orbit.radius = Math.max(controls.minDistance, Math.min(controls.maxDistance, orbit.radius * Math.exp(-ask.near * share)));
    controls.target.addScaledVector(ask.shift, share);
    camera.position.copy(controls.target).add(offset.setFromSpherical(orbit));
    camera.lookAt(controls.target);
    ask.theta *= 1 - share;
    ask.phi *= 1 - share;
    ask.near *= 1 - share;
    ask.shift.multiplyScalar(1 - share);
    if (share === 1) clear(ask);
    invalidate();
  }, -2);

  // After it: the lens for this height, further away or nearer for the same picture.
  useFrame(() => {
    if (camera === null || controls === null || boxes === null) return;
    const now = standOf(camera, controls.target);
    const fov = fovAt(now.polar);
    if (Math.abs(fov - camera.fov) > 1e-4) {
      const by = Math.tan((camera.fov * Math.PI) / 360) / Math.tan((fov * Math.PI) / 360);
      camera.position.sub(controls.target).multiplyScalar(by).add(controls.target);
      camera.fov = fov;
      camera.updateProjectionMatrix();
    }
    const longer = stretch(now.polar);
    controls.minDistance = MIN_DISTANCE_MM * longer;
    if (framed.current !== null) controls.maxDistance = (framed.current.stand.distance / stretch(framed.current.stand.polar)) * 4 * longer;
    if (turn === undefined) return;
    camera.updateMatrixWorld();
    const home = framed.current === null || (framed.current.place === "home" && swing.current === null && still());
    turn.tell({ rotation: rotation.extractRotation(camera.matrixWorldInverse), polar: now.polar, azimuth: now.azimuth }, { side: sideAt(now.polar, now.azimuth), home });
  });

  return { framed, still, frame, refit };
}
