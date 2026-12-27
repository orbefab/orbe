// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
import { OrbitControls } from "@react-three/drei/core/OrbitControls";
import { PerspectiveCamera } from "@react-three/drei/core/PerspectiveCamera";
import { useFrame, useThree } from "@react-three/fiber";
import { type ComponentRef, useEffect, useRef, useSyncExternalStore } from "react";
import { type Camera, MOUSE, PerspectiveCamera as PerspImpl, TOUCH, Vector3 } from "three";
import { type Box, CAMERA_FOV_DEG, MIN_DISTANCE_MM, openingOffset, union } from "./camera-frame";
import { POLE, type Stand } from "./turn/sides";
import type { Turn } from "./turn/turn";
import { place, settle, useTurn } from "./turn/use-turn";
import { bestFit, easeFit, type Fit, NO_FIT, type Rect, viewOffset } from "./view-fit";

/** The controls drei's OrbitControls makes: three-stdlib's class, not three's own. They differ:
 * this one keeps its turn and pan to itself, so the cube and the keys move the camera on their own. */
export type OrbitControlsImpl = ComponentRef<typeof OrbitControls>;

const MOUSE_DOES = { LEFT: MOUSE.ROTATE, MIDDLE: MOUSE.DOLLY, RIGHT: MOUSE.PAN };
const TOUCH_DOES = { ONE: TOUCH.ROTATE, TWO: TOUCH.DOLLY_PAN };
// One finger is not a control. A value outside the TOUCH enum hits OrbitControls' default and
// leaves that finger alone, so the page can scroll it.
const PAGE_FINGER = -1 as TOUCH;
const PAGE_TOUCH_DOES = { ONE: PAGE_FINGER, TWO: TOUCH.DOLLY_ROTATE };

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
  set(next: readonly Box[]): void;
  subscribe(listener: () => void): () => void;
}

export function createFramingStore(): FramingStore {
  let current: readonly Box[] | null = null;
  const listeners = new Set<() => void>();
  return {
    get: () => current,
    set(next) {
      current = next;
      for (const listener of listeners) listener();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

const corner = new Vector3();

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

/** An easing ends once a frame moves the camera less than this share of its distance to its target.
 * What is then left of it is a tenth of a pixel, and goes at once. */
const RESTS = 1e-5;

const sameFit = (a: Fit, b: Fit) => a.scale === b.scale && a.x === b.x && a.y === b.y;

/** Orbits the build, all the way over and under it. The first scene starts framed on `framing`'s
 * boxes. A later scene keeps the camera where the person left it, unless its bounds moved past
 * `REFRAME_MM`, such as when a part is added or moved away. A canvas that changes size frames them
 * again for its new shape, unless the person has moved the camera since it was framed. With
 * `refits`, it then keeps the turn and the pan and scales the distance, so the board fills as much
 * of the new shape. With `pageScroll`, one finger scrolls the page and two fingers orbit and zoom. */
export function CameraRig({
  framing,
  pageScroll = false,
  refits = false,
  turn,
  free,
}: {
  framing: FramingStore;
  pageScroll?: boolean;
  refits?: boolean;
  /** What the cube, the house and the keys ask of the camera, and where it tells them it stands. */
  turn?: Turn;
  /** The room the cards leave, in canvas px, or null for the whole canvas. The scene moves into
   * it, and shrinks to fit it when it must, through the camera's view offset. */
  free?: readonly Rect[] | null;
}) {
  const boxes = useSyncExternalStore(framing.subscribe, framing.get);
  const made = useThree((state) => state.camera);
  const camera = made instanceof PerspImpl ? made : null;
  const controls = useThree((state) => state.controls) as OrbitControlsImpl | null;
  const get = useThree((state) => state.get);
  const invalidate = useThree((state) => state.invalidate);
  const [ox, oy, oz] = openingOffset();
  // What the camera last framed.
  const framed = useRef<{ camera: Camera; controls: OrbitControlsImpl; bounds: Box } | null>(null);
  // The fit the scene eases toward, whether to work it out again before the next frame, and
  // whether to go straight there: when the scene is framed afresh, the canvas changes size or the
  // cards first leave it room. A card opening or closing and a swing to a side ease it.
  const fit = useRef({ now: NO_FIT, to: NO_FIT, again: true, snap: true, roomed: false, width: 0, height: 0 });

  /** The place in the room the cards leave for the build as `seen` draws it with no offset. */
  const fitFor = (seen: PerspImpl): Fit => {
    const { width, height } = get().size;
    if (free == null || boxes === null || width === 0 || height === 0) return NO_FIT;
    seen.updateMatrixWorld();
    return bestFit({ x: 0, y: 0, width, height }, boardRect(seen, boxes, width, height), free, fit.current.to);
  };

  const rig = useTurn({
    camera,
    controls,
    boxes,
    turn,
    onSwing(stand: Stand) {
      if (camera === null) return;
      const there = camera.clone();
      there.clearViewOffset();
      place(there, new Vector3(), stand);
      fit.current.to = fitFor(there);
    },
  });

  const frame = (force: boolean) => {
    if (camera === null || controls === null || boxes === null) return;
    const bounds = union(boxes);
    const last = framed.current;
    if (!force && last !== null && last.camera === camera && last.controls === controls && sameBounds(last.bounds, bounds)) return;
    // A build seen from a side stays seen from there.
    rig.frame((rig.still() ? rig.framed.current?.place : null) ?? "home");
    framed.current = { camera, controls, bounds };
    fit.current.again = true;
    fit.current.snap = true;
  };
  const latestFrame = useRef(frame);
  latestFrame.current = frame;
  useEffect(() => frame(false), [boxes, camera, controls, get]);

  useEffect(() => {
    fit.current.again = true;
    if (free != null && !fit.current.roomed) {
      fit.current.roomed = true;
      fit.current.snap = true;
    }
  }, [free]);

  useEffect(() => {
    if (!pageScroll || controls === null || !(controls.domElement instanceof HTMLElement)) return;
    return pageTouches(controls.domElement);
  }, [controls, pageScroll]);

  // The scene's place in the room the cards leave. It is worked out when that room or the
  // framing changes, not while the person orbits, and eased toward.
  useFrame((state) => {
    if (camera === null) return;
    const { width, height } = state.size;
    const now = fit.current;
    if (now.again || now.width !== width || now.height !== height) {
      if (now.width !== width || now.height !== height) {
        now.snap = true;
        // A window that changes size frames the board afresh for its new shape, as a page
        // loaded at that size does, unless the person has moved the camera since it was framed.
        if (now.width > 0 && width > 0 && height > 0) {
          if (rig.still()) latestFrame.current(true);
          else if (refits) rig.refit();
        }
      }
      now.again = false;
      now.width = width;
      now.height = height;
      // The board as drawn with no offset. The offset goes back on below, from where the
      // picture was, so it eases.
      camera.clearViewOffset();
      now.to = fitFor(camera);
    }
    const next = now.snap ? now.to : easeFit(now.now, now.to);
    now.snap = false;
    const offset = camera.view?.enabled === true;
    if (sameFit(next, NO_FIT)) {
      if (offset) camera.clearViewOffset();
    } else if (!offset || !sameFit(next, now.now) || camera.view?.width !== width || camera.view?.height !== height) {
      camera.setViewOffset(...viewOffset(next, width, height));
    }
    now.now = next;
    if (!sameFit(next, now.to)) invalidate();
  });

  // At the far end of the orbit the depth step is wider than the shadow plane's 0.3 mm
  // clearance, and the shadow fails the depth test. distance/200 keeps the step under that
  // clearance. Up close the plane stays at 0.1.
  const stood = useRef(new Vector3());
  useFrame(() => {
    if (camera === null || controls === null) return;
    // A drag eases out over the frames after it, and rests where it leads.
    if (camera.position.distanceTo(stood.current) > camera.position.distanceTo(controls.target) * RESTS) invalidate();
    else if (controls.enabled) settle(controls);
    stood.current.copy(camera.position);
    const near = Math.max(0.1, camera.position.distanceTo(controls.target) / 200);
    if (Math.abs(camera.near - near) >= 1e-4) {
      camera.near = near;
      camera.updateProjectionMatrix();
    }
    // The marks and the labels placed after this lie where this frame draws the scene.
    camera.updateMatrixWorld();
  });

  return (
    <>
      <PerspectiveCamera far={12000} fov={CAMERA_FOV_DEG} makeDefault near={0.1} position={[ox, oy, oz]} />
      <OrbitControls
        dampingFactor={0.12}
        enableDamping
        keyEvents={false}
        makeDefault
        maxPolarAngle={Math.PI - POLE}
        minDistance={MIN_DISTANCE_MM}
        minPolarAngle={POLE}
        mouseButtons={MOUSE_DOES}
        touches={pageScroll ? PAGE_TOUCH_DOES : TOUCH_DOES}
      />
    </>
  );
}
