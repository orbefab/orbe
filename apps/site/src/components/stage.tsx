import { cn } from "@orbe/brand/classes";
import { drawnByCard } from "@orbe/viewer/card";
import { type CSSProperties, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";

let card = false;

/** Whether a graphics card draws the page, as `hasWebgl` last found. */
export const hasCard = () => card;

/** True when this browser can create a WebGL 2 context. The current three.js needs WebGL 2, so a
 * WebGL 1 context is a blank view, not a scene that is still loading. */
export function hasWebgl(): boolean {
  try {
    const canvas = document.createElement("canvas");
    const gl = canvas.getContext("webgl2");
    if (gl === null) return false;
    card = drawnByCard(gl);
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

/** A Block's pictures of the live view before it runs, and how wide and how high its circuit is in them,
 * as shares of a picture's width. */
export interface Scene {
  readonly dark: string;
  readonly light: string;
  readonly board: readonly [wide: number, high: number];
}

/** How wide a scene's picture is, so that its circuit has the size the live view's camera gives it in
 * the same box: `usable` in packages/viewer/src/camera-frame.ts, in CSS, so it holds before any script. */
const placed = ([wide, high]: Scene["board"]) =>
  `min(max(100cqw - 112px, min(100cqw, 480px) * 0.9) / ${wide}, max(100cqh - 112px, 50cqh) / ${high})`;

/** The live view's first picture, dark or light as the page is. A background, since a browser loads only
 * the one it shows. */
export function ScenePicture({ alt, of: { dark, light, board } }: { alt: string; of: Scene }) {
  return (
    <div className="absolute inset-0 [container-type:size]">
      <div
        aria-label={alt}
        className="absolute inset-0 bg-(image:--light) bg-center bg-no-repeat dark:bg-(image:--dark)"
        role="img"
        style={{ "--dark": `url(${dark})`, "--light": `url(${light})`, backgroundSize: placed(board) } as CSSProperties}
      />
    </div>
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
}: {
  label: string;
  children: () => ReactNode;
  onWebgl?: (webgl: boolean) => void;
  picture?: string | null;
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
    <div className={cn("scheme-dark relative h-[min(62vh,560px)] overflow-hidden rounded-[20px] shadow-window", GROUND)}>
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
