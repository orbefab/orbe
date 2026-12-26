import { cn } from "@orbe/brand/classes";
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";

/** True when this browser can create a WebGL 2 context. The current three.js needs WebGL 2, so a
 * WebGL 1 context is a blank view, not a scene that is still loading. */
export function hasWebgl(): boolean {
  try {
    const canvas = document.createElement("canvas");
    const gl = canvas.getContext("webgl2");
    if (gl === null) return false;
    gl.getExtension("WEBGL_lose_context")?.loseContext();
    return true;
  } catch {
    return false;
  }
}

/** What a view stands on until it draws: the colour of the background it starts with, light or dark
 * as the page is. */
export const GROUND = "bg-[#c3ad8b] text-[#1b1c20] dark:bg-[#1f1610] dark:text-screen-foreground";

/** A drawing of what the stage shows, on a dark ground with a little light behind it so black parts
 * and cables show. */
export function StagePicture({ alt, src }: { alt: string; src: string }) {
  return (
    <img
      alt={alt}
      className="absolute inset-0 size-full object-contain dark:bg-[radial-gradient(closest-side,#4a3b30,transparent)] dark:brightness-112"
      height={360}
      src={src}
      width={480}
    />
  );
}

/** The box a 3D view draws in. The page's HTML holds its picture, and the browser puts the view in
 * its place once the page hydrates, so the page's text never waits for three.js. With no WebGL the
 * box says so and draws nothing, so the controls never appear over a blank stage. */
export function Stage({
  label,
  children,
  onWebgl,
  picture = null,
  fill = false,
}: {
  label: string;
  children: () => ReactNode;
  onWebgl?: (webgl: boolean) => void;
  picture?: string | null;
  /** Fill the parent instead of the fixed stage height. The embed route uses this. */
  fill?: boolean;
}) {
  const [webgl, setWebgl] = useState<boolean | null>(null);
  const [drawn, setDrawn] = useState(false);
  const frame = useRef<HTMLDivElement>(null);
  const report = useRef(onWebgl);
  report.current = onWebgl;
  useLayoutEffect(() => {
    const ok = hasWebgl();
    setWebgl(ok);
    report.current?.(ok);
  }, []);
  useEffect(() => {
    if (webgl !== true) return;
    const node = frame.current;
    if (node === null) return;
    const see = () => setDrawn(node.querySelector("canvas") !== null);
    see();
    const observer = new MutationObserver(see);
    observer.observe(node, { childList: true, subtree: true });
    return () => observer.disconnect();
  }, [webgl]);
  return (
    <div
      className={cn(
        "scheme-dark relative overflow-hidden",
        GROUND,
        fill ? "h-full min-h-0" : "h-[min(62vh,560px)] rounded-[20px] shadow-window",
      )}
    >
      {picture === null || drawn ? null : <StagePicture alt="" src={picture} />}
      {webgl === false ? (
        <p
          className={cn("absolute inset-x-0 px-6 text-center text-[15px]", picture === null ? "top-1/2 -translate-y-1/2" : "bottom-4")}
          data-testid="no-webgl"
        >
          Your browser can't show 3D here.
        </p>
      ) : (
        <>
          {drawn ? null : (
            <p
              className={cn(
                "absolute inset-x-0 px-6 text-center text-[15px]",
                picture === null ? "top-1/2 -translate-y-1/2" : "bottom-4",
              )}
              data-js
            >
              {label}
            </p>
          )}
          {webgl === true ? (
            <div className="absolute inset-0" ref={frame}>
              {children()}
            </div>
          ) : null}
        </>
      )}
    </div>
  );
}
