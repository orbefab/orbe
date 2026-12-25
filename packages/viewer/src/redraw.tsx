// When the page draws. The canvas draws only when something asks, so an open page that shows
// nothing new costs nothing. What the page itself changes asks here. A session's frame asks in
// scene-view.tsx, when `changes` in pose.ts says it shows something else, and what moves by itself,
// the camera's easing and the marks' waves, asks for its next frame until it rests.

import { useThree } from "@react-three/fiber";
import { useEffect } from "react";
import type { HoverStore } from "./hover";

/** Asks for a draw each time the canvas's own tree renders, so it stands last in that tree, after
 * the effects that change the scene. Asks too when the hover changes, and when something outside
 * the page may have taken the picture or changed a label's size. */
export function Redraw({ hover }: { hover: HoverStore }) {
  const gl = useThree((state) => state.gl);
  const invalidate = useThree((state) => state.invalidate);
  useEffect(() => invalidate());
  useEffect(() => {
    const draw = () => invalidate();
    const off = hover.subscribe(draw);
    const canvas = gl.domElement;
    canvas.addEventListener("webglcontextrestored", draw);
    document.addEventListener("visibilitychange", draw);
    document.fonts?.addEventListener("loadingdone", draw);
    return () => {
      off();
      canvas.removeEventListener("webglcontextrestored", draw);
      document.removeEventListener("visibilitychange", draw);
      document.fonts?.removeEventListener("loadingdone", draw);
    };
  }, [gl, hover, invalidate]);
  return null;
}
