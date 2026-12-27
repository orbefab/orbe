// When the page draws. The canvas draws only when something asks, so an open page that shows
// nothing new costs nothing. What the page itself changes asks here, and so does all a person does
// to it. A session's frame asks in scene-view.tsx, when `changes` in pose.ts says it shows something
// else, and what moves by itself, the camera's easing and the marks' waves, asks for its next frame
// until it rests.

import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useRef } from "react";

/** What a person does to the page, or the browser does to what they were doing. */
const TOUCHED = [
  ...["pointerdown", "pointermove", "pointerup", "pointercancel", "lostpointercapture", "click", "wheel"],
  ...["touchstart", "touchmove", "touchend", "touchcancel", "keydown", "keyup", "focus", "blur", "visibilitychange"],
];

/** How long after the last picture it is drawn again. A sketch that keeps moving draws sooner. */
const AGAIN_MS = 100;

/** Asks for a draw each time the canvas's own tree renders, so it stands last in that tree, after
 * the effects that change the scene. Asks too at whatever a person does, so a change that forgot to
 * ask is seen at their next move, and when something outside the page may have taken the picture or
 * changed a label's size. */
export function Redraw() {
  const gl = useThree((state) => state.gl);
  const invalidate = useThree((state) => state.invalidate);
  useEffect(() => invalidate());
  useEffect(() => {
    const draw = () => invalidate();
    // On the way down, before a handler can stop the event. The draw comes after them all.
    const how = { capture: true, passive: true };
    for (const kind of TOUCHED) window.addEventListener(kind, draw, how);
    const canvas = gl.domElement;
    canvas.addEventListener("webglcontextrestored", draw);
    document.fonts?.addEventListener("loadingdone", draw);
    return () => {
      for (const kind of TOUCHED) window.removeEventListener(kind, draw, how);
      canvas.removeEventListener("webglcontextrestored", draw);
      document.fonts?.removeEventListener("loadingdone", draw);
    };
  }, [gl, invalidate]);

  // WebKit shows a picture only once the next one is drawn, so the last one is drawn twice.
  // `internal.frames` is how many frames are still to draw. Whoever asks sets it to 1, so a 2 is
  // this repeat with nothing new in it, and the page rests after it. Asking in a frame sets it to 2
  // as well, so this comes before all else in a frame.
  const again = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useFrame(({ internal }) => {
    clearTimeout(again.current);
    if (internal.frames === 2) {
      internal.frames = 1;
      return;
    }
    again.current = setTimeout(() => {
      if (internal.frames > 0) return;
      invalidate();
      internal.frames = 2;
    }, AGAIN_MS);
  }, -3);
  useEffect(() => () => clearTimeout(again.current), []);
  return null;
}
