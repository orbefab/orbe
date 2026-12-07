// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
import { OrbitControls } from "@react-three/drei/core/OrbitControls";
import { OrthographicCamera } from "@react-three/drei/core/OrthographicCamera";
import { PerspectiveCamera } from "@react-three/drei/core/PerspectiveCamera";
import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { type Camera, MOUSE, OrthographicCamera as OrthoImpl, PerspectiveCamera as PerspImpl, TOUCH } from "three";
import type { OrbitControls as OrbitControlsImpl } from "three/addons/controls/OrbitControls.js";
import {
  CAMERA_FOV_DEG,
  type CameraMode,
  cameraPosition,
  frameView,
  MIN_DISTANCE_MM,
  TOP_VIEW_ZOOM,
  tiltedOffset,
  union,
} from "./camera-frame";
import type { Box } from "./wire-geometry";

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

// The top camera's up is world -Z, so the part frame's +Y points up the screen. The camera
// has it from its creation, so the controls orbit about Z, and they hold the camera on +Y
// above the target: polar angle 90 degrees, azimuth 0.
const TOP_UP = [0, 0, -1] as const;

/** Orbit in 3D, or pan and zoom straight down in the top view. The first scene and each mode
 * start framed on `framing`'s boxes. A later scene keeps the camera where the person left it,
 * unless its bounds moved past `REFRAME_MM`, such as when a part is added or moved away. With
 * `pageScroll`, one finger scrolls the page and two fingers orbit and zoom (or pan and zoom, in
 * the top view). */
export function CameraRig({ mode, framing, pageScroll = false }: { mode: CameraMode; framing: FramingStore; pageScroll?: boolean }) {
  const boxes = useSyncExternalStore(framing.subscribe, framing.get);
  const camera = useThree((state) => state.camera);
  const controls = useThree((state) => state.controls) as OrbitControlsImpl | null;
  const get = useThree((state) => state.get);
  const [ox, oy, oz] = tiltedOffset();
  // What the camera last framed. A mode change brings its own camera and controls.
  const framed = useRef<{ mode: CameraMode; camera: Camera; controls: OrbitControlsImpl; bounds: Box } | null>(null);

  useEffect(() => {
    if (controls === null || boxes === null) return;
    const bounds = union(boxes);
    const last = framed.current;
    const same = last !== null && last.mode === mode && last.camera === camera && last.controls === controls;
    if (same && sameBounds(last.bounds, bounds)) return;
    framed.current = { mode, camera, controls, bounds };
    const { size } = get();
    const view = frameView(mode, boxes, size);
    const [px, py, pz] = cameraPosition(view);
    camera.position.set(px, py, pz);
    if (camera instanceof OrthoImpl && view.mode === "top") camera.zoom = view.zoom;
    camera.updateProjectionMatrix();
    if (view.mode === "tilted") controls.maxDistance = view.distance * 4;
    controls.target.set(...view.target);
    controls.update();
  }, [boxes, camera, controls, get, mode]);

  useEffect(() => {
    if (!pageScroll || controls === null || !(controls.domElement instanceof HTMLElement)) return;
    return pageTouches(controls.domElement);
  }, [controls, pageScroll]);

  // At the far end of the orbit the depth step is wider than the shadow plane's 0.3 mm
  // clearance, and the shadow fails the depth test. distance/200 keeps the step under that
  // clearance. Up close the plane stays at 0.1.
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
        <PerspectiveCamera far={4000} fov={CAMERA_FOV_DEG} makeDefault near={0.1} position={[ox, oy, oz]} />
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
