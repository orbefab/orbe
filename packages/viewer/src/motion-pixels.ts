// Fewer pixels while the view moves, on a device too slow to draw them all. Moving hides it, and a
// view at rest is always drawn in full.
import { useFrame } from "@react-three/fiber";
import type { EffectComposer } from "postprocessing";
import { type RefObject, useRef } from "react";
import { Matrix4, Vector2, type WebGLRenderTarget } from "three";
import { Pace } from "./pace";
import { hasCard } from "./stage";

/** The pixels for each CSS pixel of a softer picture. */
const SOFT = 1;

/** Draws what `composer` holds at `width` by `height`. Its last pass stretches that over the
 * canvas, which keeps its own size: a canvas that changes size stops a slow device for 40 ms. */
function resize(composer: EffectComposer, width: number, height: number): void {
  if (composer.inputBuffer.width === width && composer.inputBuffer.height === height) return;
  // The depth the effects read. Its type leaves it out, though every instance has it.
  const { depthRenderTarget } = composer as unknown as { depthRenderTarget: WebGLRenderTarget | null };
  for (const each of [composer.inputBuffer, composer.outputBuffer, depthRenderTarget, ...composer.passes]) each?.setSize(width, height);
}

/** Has `composer` draw a moving view with fewer pixels on a slow device. */
export function useMotionPixels(composer: RefObject<EffectComposer | null>): void {
  const pace = useRef(new Pace());
  const seen = useRef(new Matrix4());
  const size = useRef(new Vector2());
  useFrame(({ camera, gl, invalidate }) => {
    const ratio = gl.getPixelRatio();
    // Without a graphics card the page draws less already, and always the same.
    if (composer.current == null || ratio <= SOFT || !hasCard(gl)) return;
    camera.updateMatrixWorld();
    const moves = !seen.current.equals(camera.matrixWorld);
    seen.current.copy(camera.matrixWorld);
    const { soft, again } = pace.current.picture(performance.now(), moves);
    const { x, y } = gl.getDrawingBufferSize(size.current).multiplyScalar(soft ? SOFT / ratio : 1);
    resize(composer.current, Math.round(x), Math.round(y));
    if (again) invalidate();
  });
}
