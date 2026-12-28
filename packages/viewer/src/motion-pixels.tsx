// Fewer pixels while the view moves, on a device that cannot keep up with the full number. A picture
// that moves hides them, and one that rests is drawn in full again.
import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useRef } from "react";
import { Matrix4 } from "three";

/** Pictures of a moving view further apart than this, in ms, on average, are late. A screen of 60
 * pictures a second shows one each 16.7 ms. */
const LATE_MS = 20;
/** The least pixels for each CSS pixel, and how many go at a time. */
const LEAST = 1;
const STEP = 0.25;
/** How long the view rests before it is drawn in full. */
const REST_MS = 150;

export function MotionPixels() {
  const gl = useThree((state) => state.gl);
  const setDpr = useThree((state) => state.setDpr);
  const invalidate = useThree((state) => state.invalidate);
  const last = useRef({ view: new Matrix4(), at: 0, gap: 0, count: 0, full: 0, moving: Number.POSITIVE_INFINITY });
  const rest = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useFrame(({ camera }) => {
    const now = performance.now();
    const its = last.current;
    camera.updateMatrixWorld();
    if (its.view.equals(camera.matrixWorld)) return;
    its.view.copy(camera.matrixWorld);
    const gap = now - its.at;
    its.at = now;
    if (rest.current === undefined) {
      Object.assign(its, { full: gl.getPixelRatio(), gap: 0, count: 0 });
      if (its.moving < its.full) setDpr(its.moving);
    } else {
      its.gap += gap;
      its.count += 1;
      if (its.count === 8) {
        const ratio = gl.getPixelRatio();
        if (its.gap / its.count > LATE_MS && ratio > LEAST) {
          its.moving = Math.max(LEAST, ratio - STEP);
          setDpr(its.moving);
        }
        Object.assign(its, { gap: 0, count: 0 });
      }
    }
    clearTimeout(rest.current);
    rest.current = setTimeout(() => {
      rest.current = undefined;
      if (gl.getPixelRatio() === its.full) return;
      setDpr(its.full);
      invalidate();
    }, REST_MS);
  }, -4);
  useEffect(() => () => clearTimeout(rest.current), []);
  return null;
}
