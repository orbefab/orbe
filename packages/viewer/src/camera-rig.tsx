// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
import { OrbitControls } from "@react-three/drei/core/OrbitControls";
import { OrthographicCamera } from "@react-three/drei/core/OrthographicCamera";
import { PerspectiveCamera } from "@react-three/drei/core/PerspectiveCamera";
import { useFrame, useThree } from "@react-three/fiber";
import { type ComponentRef, useEffect, useRef, useSyncExternalStore } from "react";
import { type Camera, MOUSE, OrthographicCamera as OrthoImpl, PerspectiveCamera as PerspImpl, Quaternion, Spherical, TOUCH, Vector3 } from "three";
import {
  type Box,
  type CameraMode,
  cameraPosition,
  frameView,
  lens,
  MIN_DISTANCE_MM,
  TOP_VIEW_ZOOM,
  tiltedOffset,
  union,
} from "./camera-frame";
import { useLook } from "./look";
import { bestFit, easeFit, type Fit, NO_FIT, type Rect, viewOffset } from "./view-fit";

/** The controls drei's OrbitControls makes: three-stdlib's class, not three's own. They differ:
 * this one keeps its turn and pan to itself, so the pad moves the camera on its own. */
export type OrbitControlsImpl = ComponentRef<typeof OrbitControls>;

const ORBIT_MOUSE = { LEFT: MOUSE.ROTATE, MIDDLE: MOUSE.DOLLY, RIGHT: MOUSE.PAN };
const ORBIT_TOUCH = { ONE: TOUCH.ROTATE, TWO: TOUCH.DOLLY_PAN };
const TOP_MOUSE = { LEFT: MOUSE.PAN, MIDDLE: MOUSE.DOLLY, RIGHT: MOUSE.PAN };
const TOP_TOUCH = { ONE: TOUCH.PAN, TWO: TOUCH.DOLLY_PAN };
// One finger is not a control. A value outside the TOUCH enum hits OrbitControls' default and
// leaves that finger alone, so the page can scroll it.
const PAGE_FINGER = -1 as TOUCH;
const PAGE_ORBIT_TOUCH = { ONE: PAGE_FINGER, TWO: TOUCH.DOLLY_ROTATE };
const PAGE_TOP_TOUCH = { ONE: PAGE_FINGER, TWO: TOUCH.DOLLY_PAN };

/** OrbitControls sets `touch-action: none` on its own element. That property is not inherited, so
 * the canvas underneath would still take the finger. Page mode sets `pan-y` on both. One finger
 * is left out of the TOUCH enum, so the controls ignore it and the page can scroll. */
function pageTouches(element: HTMLElement): () => void {
  const canvases = element instanceof HTMLCanvasElement ? [element] : [...element.querySelectorAll("canvas")];
  const paint = () => {
    element.style.touchAction = "pan-y";
    for (const canvas of canvases) canvas.style.touchAction = "pan-y";
  };
  paint();
  return () => {
    element.style.touchAction = "none";
    for (const canvas of canvases) canvas.style.touchAction = "none";
  };
}

/** How far, in mm, any side of a new scene's bounds may move before the camera reframes. */
const REFRAME_MM = 2;

function sameBounds(a: Box, b: Box): boolean {
  for (const axis of [0, 1, 2] as const) {
    if (Math.abs(a.min[axis] - b.min[axis]) > REFRAME_MM || Math.abs(a.max[axis] - b.max[axis]) > REFRAME_MM) return false;
  }
  return true;
}

/** The boxes the camera frames, those of the scene last built, or null before the first. The
 * rig sits outside the scene's tree, which suspends while a new model loads, so the camera keeps
 * its place across that. */
export interface FramingStore {
  get(): readonly Box[] | null;
  /** `view` names what the camera looks at. Another view glides there, and coming back finds the
   * camera where the person left it. */
  set(next: readonly Box[], view?: string): void;
  view(): string;
  subscribe(listener: () => void): () => void;
}

export function createFramingStore(): FramingStore {
  let current: readonly Box[] | null = null;
  let name = "";
  const listeners = new Set<() => void>();
  return {
    get: () => current,
    view: () => name,
    set(next, view = name) {
      current = next;
      name = view;
      for (const listener of listeners) listener();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

/** The camera pad's buttons, which move the view as a drag would. Each call is one step; a held
 * button repeats it. */
export interface CameraPad {
  /** Turns the view `left` and `up` radians about its target. The top view pans instead. */
  orbit(left: number, up: number): void;
  /** Moves the view by a share of the canvas: 1 is its whole height. */
  pan(x: number, y: number): void;
  /** Zooms in by `by` > 1, or out by `by` < 1. */
  zoom(by: number): void;
  /** Frames the scene again, as when it first opened. */
  reframe(): void;
}

/** A pad whose buttons reach the rig once it has mounted, and do nothing before. */
export function createCameraPad(): CameraPad & { attach(pad: CameraPad | null): void } {
  let to: CameraPad | null = null;
  return {
    attach(pad) {
      to = pad;
    },
    orbit: (left, up) => to?.orbit(left, up),
    pan: (x, y) => to?.pan(x, y),
    zoom: (by) => to?.zoom(by),
    reframe: () => to?.reframe(),
  };
}

const corner = new Vector3();

/** What the pad has asked of the camera and not yet done: a turn about the target, in radians,
 * and a move of camera and target together, in mm. */
interface PadMove {
  theta: number;
  phi: number;
  readonly shift: Vector3;
}

const offset = new Vector3();
const orbit = new Spherical();
const toYUp = new Quaternion();
const Y_UP = new Vector3(0, 1, 0);
const axis = new Vector3();

/** Spends a `share` of `move` on the camera and its target, as OrbitControls spends a drag:
 * turned about the target, held between its polar limits, and looking at it. */
function stepPad(camera: Camera, controls: OrbitControlsImpl, move: PadMove, share: number): void {
  const { target } = controls;
  toYUp.setFromUnitVectors(camera.up, Y_UP);
  offset.copy(camera.position).sub(target).applyQuaternion(toYUp);
  orbit.setFromVector3(offset);
  orbit.theta += move.theta * share;
  orbit.phi = Math.max(controls.minPolarAngle, Math.min(controls.maxPolarAngle, orbit.phi + move.phi * share));
  orbit.makeSafe();
  target.addScaledVector(move.shift, share);
  offset.setFromSpherical(orbit).applyQuaternion(toYUp.invert());
  camera.position.copy(target).add(offset);
  camera.lookAt(target);
  move.theta *= 1 - share;
  move.phi *= 1 - share;
  move.shift.multiplyScalar(1 - share);
  // What is left is under a thousandth of a mm at the board, and stops.
  if (Math.abs(move.theta) < 1e-7 && Math.abs(move.phi) < 1e-7 && move.shift.lengthSq() < 1e-8) clearPad(move);
}

function clearPad(move: PadMove): void {
  move.theta = 0;
  move.phi = 0;
  move.shift.set(0, 0, 0);
}

const padIdle = (move: PadMove) => move.theta === 0 && move.phi === 0 && move.shift.lengthSq() === 0;

/** The box around `boxes` on a `width` by `height` canvas, as `camera` draws it with no view
 * offset, or null when it is behind the camera. */
function boardRect(camera: Camera, boxes: readonly Box[], width: number, height: number): Rect | null {
  const { min, max } = union(boxes);
  let left = Number.POSITIVE_INFINITY;
  let top = Number.POSITIVE_INFINITY;
  let right = Number.NEGATIVE_INFINITY;
  let bottom = Number.NEGATIVE_INFINITY;
  for (let k = 0; k < 8; k += 1) {
    corner.set(k & 1 ? max[0] : min[0], k & 2 ? max[1] : min[1], k & 4 ? max[2] : min[2]).project(camera);
    if (corner.z > 1) return null;
    const x = ((corner.x + 1) / 2) * width;
    const y = ((1 - corner.y) / 2) * height;
    left = Math.min(left, x);
    right = Math.max(right, x);
    top = Math.min(top, y);
    bottom = Math.max(bottom, y);
  }
  return { x: left, y: top, width: right - left, height: bottom - top };
}

const sameFit = (a: Fit, b: Fit) => a.scale === b.scale && a.x === b.x && a.y === b.y;

/** Where the camera stands, what it looks at and its zoom. */
/** The most the camera steps back for a build in the hand, so its screen stays readable. */
const STEP_BACK = 1.7;

interface Pose {
  readonly position: readonly [number, number, number];
  readonly target: readonly [number, number, number];
  readonly zoom: number;
}

function poseOf(camera: Camera, controls: OrbitControlsImpl): Pose {
  const { x, y, z } = camera.position;
  const at = controls.target;
  return { position: [x, y, z], target: [at.x, at.y, at.z], zoom: camera instanceof OrthoImpl ? camera.zoom : 1 };
}

/** Whether two poses are one, within a thousandth of a mm, as a camera nobody moved stays. */
function samePose(a: Pose, b: Pose): boolean {
  const near = (p: readonly number[], q: readonly number[]) => p.every((value, k) => Math.abs(value - (q[k] ?? 0)) < 1e-3);
  return near(a.position, b.position) && near(a.target, b.target) && Math.abs(a.zoom - b.zoom) < 1e-6;
}

// The top camera's up is world -Z, so the part frame's +Y points up the screen. The camera
// has it from its creation, so the controls orbit about Z, and they hold the camera on +Y
// above the target: polar angle 90 degrees, azimuth 0.
const TOP_UP = [0, 0, -1] as const;

/** Orbit in 3D, or pan and zoom straight down in the top view. The first scene and each mode
 * start framed on `framing`'s boxes. A later scene keeps the camera where the person left it,
 * unless its bounds moved past `REFRAME_MM`, such as when a part is added or moved away. A canvas
 * that changes size frames them again for its new shape, unless the person has moved the camera
 * since it was framed. With
 * `pageScroll`, one finger scrolls the page and two fingers orbit and zoom (or pan and zoom, in
 * the top view). */
export function CameraRig({
  mode,
  framing,
  pageScroll = false,
  pad,
  free,
}: {
  mode: CameraMode;
  framing: FramingStore;
  pageScroll?: boolean;
  pad?: ReturnType<typeof createCameraPad>;
  /** The room the cards leave, in canvas px, or null for the whole canvas. The scene moves into
   * it, and shrinks to fit it when it must, through the camera's view offset. */
  free?: readonly Rect[] | null;
}) {
  const boxes = useSyncExternalStore(framing.subscribe, framing.get);
  const camera = useThree((state) => state.camera);
  const controls = useThree((state) => state.controls) as OrbitControlsImpl | null;
  const get = useThree((state) => state.get);
  const [ox, oy, oz] = tiltedOffset();
  // What the camera last framed, and where that left it. A mode change brings its own camera and
  // controls.
  const framed = useRef<{ mode: CameraMode; camera: Camera; controls: OrbitControlsImpl; bounds: Box; pose: Pose } | null>(null);
  // The fit the scene eases toward, whether to work it out again before the next frame, and
  // whether to go straight there: when the scene is framed afresh, the canvas changes size or the
  // cards first leave it room. Only a card opening or closing eases it.
  const fit = useRef({ now: NO_FIT, to: NO_FIT, again: true, snap: true, roomed: false, width: 0, height: 0 });
  // The pad's moves still to make. The frame loop spends them as the controls spend a drag.
  const padMove = useRef<PadMove>({ theta: 0, phi: 0, shift: new Vector3() });

  /** The view the camera shows, where a person left each one, and the way to the next. */
  const views = useRef({ name: "", left: new Map<string, Pose>() });
  const glide = useRef<{ from: Pose; to: Pose; at: number | null } | null>(null);
  const goTo = (name: string) => {
    if (controls === null || boxes === null || mode !== "tilted") return;
    const last = framed.current;
    const now = poseOf(camera, controls);
    const { left, name: was } = views.current;
    // A glide still under way, or a build in the hand, is no place a person chose.
    if (glide.current === null && was !== "held") {
      if (last !== null && !samePose(last.pose, now)) left.set(was, now);
      else left.delete(was);
    }
    views.current.name = name;
    const from = now;
    latestFrame.current(true);
    let to = left.get(name) ?? poseOf(camera, controls);
    if (name === "held") {
      // The hand is dragging, so the camera only steps back along the way it looks.
      const aim = new Vector3(...from.target);
      const back = new Vector3(...from.position).sub(aim);
      const fits = new Vector3(...to.position).distanceTo(new Vector3(...to.target));
      const target = aim.clone().setY(Math.max(aim.y, to.target[1]) + 14);
      to = { ...from, target: target.toArray(), position: back.multiplyScalar(Math.min(STEP_BACK, Math.max(1, fits / back.length()))).add(target).toArray() };
    }
    const still = typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    fit.current.snap = still;
    if (!still) glide.current = { from, to, at: null };
    else {
      camera.position.set(...to.position);
      controls.target.set(...to.target);
      controls.update();
    }
  };
  const frame = (force: boolean) => {
    if (controls === null || boxes === null) return;
    const bounds = union(boxes);
    const last = framed.current;
    const same = last !== null && last.mode === mode && last.camera === camera && last.controls === controls;
    if (!force && same && sameBounds(last.bounds, bounds)) return;
    const { size } = get();
    const view = frameView(mode, boxes, size);
    // A drag or a pad press just before leaves turn and pan to ease out over the next frames.
    // The pad's is dropped, and an update with damping off spends the drag's at once, so the
    // camera lands on the framing and stays there, and a later resize still finds it there.
    clearPad(padMove.current);
    const damping = controls.enableDamping;
    controls.enableDamping = false;
    controls.update();
    const [px, py, pz] = cameraPosition(view);
    camera.position.set(px, py, pz);
    if (camera instanceof OrthoImpl && view.mode === "top") camera.zoom = view.zoom;
    camera.updateProjectionMatrix();
    if (view.mode === "tilted") controls.maxDistance = view.distance * 4;
    controls.target.set(...view.target);
    controls.update();
    controls.enableDamping = damping;
    framed.current = { mode, camera, controls, bounds, pose: poseOf(camera, controls) };
    fit.current.again = true;
    fit.current.snap = true;
  };
  const shown = useLook();
  const lensNow = useRef(shown);
  const latestFrame = useRef(frame);
  latestFrame.current = frame;
  useEffect(() => {
    const name = framing.view();
    if (framed.current !== null && name !== views.current.name && mode === "tilted") goTo(name);
    else {
      views.current.name = name;
      frame(false);
    }
  }, [boxes, camera, controls, get, mode]);
  // A hand on the view stops a glide where it is.
  useEffect(() => {
    if (controls === null) return;
    const stop = () => {
      glide.current = null;
    };
    controls.addEventListener("start", stop);
    return () => controls.removeEventListener("start", stop);
  }, [controls]);
  useFrame(({ clock }) => {
    const now = glide.current;
    if (now === null || controls === null) return;
    now.at ??= clock.elapsedTime;
    const share = Math.min(1, (clock.elapsedTime - now.at) / 0.5);
    const eased = share * share * (3 - 2 * share);
    const mix = (a: readonly number[], b: readonly number[]) => a.map((value, k) => value + ((b[k] as number) - value) * eased) as [number, number, number];
    camera.position.set(...mix(now.from.position, now.to.position));
    controls.target.set(...mix(now.from.target, now.to.target));
    camera.lookAt(controls.target);
    // Where the scene falls in the picture changes on the way.
    fit.current.again = true;
    if (share === 1) glide.current = null;
  }, -3);
  // Another look may bring another lens, and a camera nobody moved takes its place at once.
  useEffect(() => {
    if (lensNow.current === shown) return;
    lensNow.current = shown;
    const last = framed.current;
    if (last !== null && last.camera === camera && controls !== null && samePose(last.pose, poseOf(camera, controls))) latestFrame.current(true);
  }, [camera, controls, shown]);

  useEffect(() => {
    fit.current.again = true;
    if (free != null && !fit.current.roomed) {
      fit.current.roomed = true;
      fit.current.snap = true;
    }
  }, [free]);

  useEffect(() => {
    if (pad === undefined || controls === null) return;
    const move = padMove.current;
    // Moves the target, and the camera with it, `x` to the screen's left and `y` up, in shares of
    // the height the camera sees at the target, as OrbitControls pans a drag of that share.
    const pan = (x: number, y: number) => {
      const seen =
        camera instanceof OrthoImpl
          ? (camera.top - camera.bottom) / camera.zoom
          : camera instanceof PerspImpl
            ? 2 * camera.position.distanceTo(controls.target) * Math.tan((camera.fov * Math.PI) / 360)
            : 0;
      camera.updateMatrix();
      move.shift.addScaledVector(axis.setFromMatrixColumn(camera.matrix, 0), -x * seen);
      move.shift.addScaledVector(axis.setFromMatrixColumn(camera.matrix, 1), y * seen);
    };
    pad.attach({
      orbit(left, up) {
        if (camera instanceof OrthoImpl) {
          pan(-left * 0.5, -up * 0.5);
        } else {
          move.theta -= left;
          move.phi -= up;
        }
      },
      pan,
      // The controls scale the distance by what dollyIn is given, as the wheel does with 0.95 to
      // come closer, and update.
      zoom: (by) => controls.dollyIn(1 / by),
      reframe: () => latestFrame.current(true),
    });
    return () => pad.attach(null);
  }, [camera, controls, pad]);

  // Before the controls' own update, which then clamps the camera and eases any drag as well.
  useFrame(() => {
    const move = padMove.current;
    if (controls === null || padIdle(move)) return;
    stepPad(camera, controls, move, controls.enableDamping ? controls.dampingFactor : 1);
  }, -2);

  useEffect(() => {
    if (!pageScroll || controls === null || !(controls.domElement instanceof HTMLElement)) return;
    return pageTouches(controls.domElement);
  }, [controls, pageScroll]);

  // At the far end of the orbit the depth step is wider than the shadow plane's 0.3 mm
  // clearance, and the shadow fails the depth test. distance/200 keeps the step under that
  // clearance. Up close the plane stays at 0.1.
  // The scene's place in the room the cards leave. It is worked out when that room or the
  // framing changes, not while the person orbits, and eased toward.
  useFrame((state) => {
    const { width, height } = state.size;
    const now = fit.current;
    if (now.again || now.width !== width || now.height !== height) {
      if (now.width !== width || now.height !== height) {
        now.snap = true;
        // A window that changes size frames the board afresh for its new shape, as a page
        // loaded at that size does, unless the person has moved the camera since it was framed.
        const last = framed.current;
        if (now.width > 0 && width > 0 && height > 0 && last !== null && last.camera === camera && controls !== null && samePose(last.pose, poseOf(camera, controls))) {
          latestFrame.current(true);
        }
      }
      now.again = false;
      now.width = width;
      now.height = height;
      let to = NO_FIT;
      if (free != null && boxes !== null && width > 0 && height > 0) {
        // The board as drawn with no offset. The offset goes back on below, from where the
        // picture was, so it eases.
        (camera as PerspImpl | OrthoImpl).clearViewOffset();
        to = bestFit({ x: 0, y: 0, width, height }, boardRect(camera, boxes, width, height), free, now.to);
      }
      now.to = to;
    }
    const next = now.snap ? now.to : easeFit(now.now, now.to);
    now.snap = false;
    const cam = camera as PerspImpl | OrthoImpl;
    const shown = cam.view?.enabled === true;
    if (sameFit(next, NO_FIT)) {
      if (shown) cam.clearViewOffset();
    } else if (!shown || !sameFit(next, now.now) || cam.view?.width !== width || cam.view?.height !== height) {
      cam.setViewOffset(...viewOffset(next, width, height));
    }
    now.now = next;
  });

  useFrame(() => {
    if (!(camera instanceof PerspImpl) || controls === null) return;
    const near = Math.max(0.1, camera.position.distanceTo(controls.target) / 200);
    if (Math.abs(camera.near - near) < 1e-4) return;
    camera.near = near;
    camera.updateProjectionMatrix();
  });

  return (
    <>
      {mode === "top" ? (
        <OrthographicCamera
          far={2000}
          makeDefault
          near={0.1}
          position={[0, 400, 0]}
          up={TOP_UP}
          zoom={TOP_VIEW_ZOOM}
        />
      ) : (
        <PerspectiveCamera far={4000} fov={lens.fov} makeDefault near={0.1} position={[ox, oy, oz]} />
      )}
      <OrbitControls
        dampingFactor={0.12}
        enableDamping
        enableRotate={mode === "tilted"}
        keyEvents={false}
        makeDefault
        maxAzimuthAngle={mode === "tilted" ? Number.POSITIVE_INFINITY : 0}
        maxPolarAngle={mode === "tilted" ? Math.PI / 2.2 : Math.PI / 2}
        minAzimuthAngle={mode === "tilted" ? Number.NEGATIVE_INFINITY : 0}
        minDistance={MIN_DISTANCE_MM}
        minPolarAngle={mode === "tilted" ? 0.08 : Math.PI / 2}
        mouseButtons={mode === "top" ? TOP_MOUSE : ORBIT_MOUSE}
        touches={pageScroll ? (mode === "top" ? PAGE_TOP_TOUCH : PAGE_ORBIT_TOUCH) : mode === "top" ? TOP_TOUCH : ORBIT_TOUCH}
      />
    </>
  );
}
