import { HoldButton } from "@orbe/viewer/hold-button";
import { Component, type ReactNode, useEffect, useRef, useState } from "react";
import type { BlockView, ButtonHold } from "./live";
import { useHidden } from "./use-hidden";

/** What draws WebGL 2 here. */
type Graphics = "card" | "processor" | "none";

/** A browser that does not name its renderer counts as a card. */
function graphics(): Graphics {
  try {
    const gl = document.createElement("canvas").getContext("webgl2");
    if (gl === null) return "none";
    const named = gl.getExtension("WEBGL_debug_renderer_info");
    const renderer = String(gl.getParameter(named === null ? gl.RENDERER : named.UNMASKED_RENDERER_WEBGL));
    gl.getExtension("WEBGL_lose_context")?.loseContext();
    return /swiftshader|llvmpipe|softpipe|software|basic render/i.test(renderer) ? "processor" : "card";
  } catch {
    return "none";
  }
}

/** The one rule for loading the circuit with no click. It is about 3.5 MB compressed, so it loads
 * by itself only while the stage is in view, for a visitor with a mouse and a graphics card who
 * did not ask for less motion or less data. Everyone else keeps the picture and a button. */
function loadsByItself(inView: boolean, drawnBy: Graphics): boolean {
  const { connection } = navigator as { connection?: { saveData?: boolean } };
  return (
    inView &&
    drawnBy === "card" &&
    window.matchMedia("(hover: hover) and (pointer: fine)").matches &&
    !window.matchMedia("(prefers-reduced-motion: reduce)").matches &&
    connection?.saveData !== true
  );
}

/** How long nothing may arrive before the circuit counts as not loading, in ms. Each file, each
 * piece of the simulator and each message of the session starts it again, so a slow line that
 * still brings something never reaches it. */
const QUIET_MS = 30_000;

/** Runs `then` once the page has loaded and the browser is idle. Returns what cancels it. */
function onceIdle(then: () => void): () => void {
  let cancel = () => {};
  const wait = () => {
    if (typeof window.requestIdleCallback === "function") {
      const id = window.requestIdleCallback(then, { timeout: 2000 });
      cancel = () => window.cancelIdleCallback(id);
    } else {
      const id = window.setTimeout(then, 200);
      cancel = () => window.clearTimeout(id);
    }
  };
  if (document.readyState === "complete") wait();
  else {
    window.addEventListener("load", wait, { once: true });
    cancel = () => window.removeEventListener("load", wait);
  }
  return () => cancel();
}

/** Keeps a player that fails while it draws from taking the page down with it. */
class Guard extends Component<{ onFail: () => void; children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override componentDidCatch() {
    this.props.onFail();
  }
  override render() {
    return this.state.failed ? null : this.props.children;
  }
}

export interface HomePlayerProps {
  readonly name: string;
  /** The Block's picture, or null when the build has none. */
  readonly picture: string | null;
  readonly alt: string;
  /** The part Hold to press drives, or null when the scene places nothing pressable. */
  readonly hold: `@${string}` | null;
  readonly registry: string;
  readonly wasm: string;
  /** The line beside the stage while the Block plays. */
  readonly playing: string;
}

const BUTTON =
  "shrink-0 cursor-pointer rounded-full px-5 py-[9px] font-semibold text-base shadow-[inset_0_0_0_1.5px_currentColor] hover:bg-foreground/8 outline-offset-3 focus-visible:outline-3 focus-visible:outline-foreground";

/** The front page's Block. The page's HTML holds its picture, so nothing waits for the 3D view and
 * a browser with no script or no WebGL still shows the circuit. `loadsByItself` says who gets the
 * Block without a click. The picture covers the view and its controls until the Block runs, and
 * comes back when it does not load. */
export function HomePlayer({ name, picture, alt, hold: press, registry, wasm, playing }: HomePlayerProps) {
  const [drawnBy, setDrawnBy] = useState<Graphics | null>(null);
  const [step, setStep] = useState<"still" | "loading" | "live" | "failed">("still");
  // Null until the browser says, and for good in one that cannot.
  const [inView, setInView] = useState<boolean | null>(null);
  const [View, setView] = useState<typeof BlockView | null>(null);
  const hidden = useHidden();
  const box = useRef<HTMLDivElement>(null);
  const hold = useRef<ButtonHold | null>(null);
  const arrived = useRef(() => {});
  useEffect(() => onceIdle(() => setDrawnBy(graphics())), []);
  useEffect(() => {
    if (box.current === null || typeof IntersectionObserver !== "function") return;
    const observer = new IntersectionObserver((seen) => setInView(seen.at(-1)?.isIntersecting ?? null));
    observer.observe(box.current);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    if (step === "still" && drawnBy !== null && loadsByItself(inView === true, drawnBy)) setStep("loading");
  }, [step, drawnBy, inView]);
  const fail = () => setStep("failed");
  const starts = step === "loading";
  useEffect(() => {
    if (!starts) return;
    let current = true;
    import("./live").then(
      (live) => {
        if (!current) return;
        arrived.current();
        setView(() => live.BlockView);
      },
      () => current && fail(),
    );
    return () => {
      current = false;
    };
  }, [starts]);
  // A hidden tab may hold the view back, so the limit runs only while the page shows.
  useEffect(() => {
    if (!starts || hidden) return;
    let timer = 0;
    arrived.current = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(fail, QUIET_MS);
    };
    arrived.current();
    return () => {
      window.clearTimeout(timer);
      arrived.current = () => {};
    };
  }, [starts, hidden]);
  const live = step === "live";
  const started = starts || live;
  const says = live
    ? playing
    : starts
      ? "Loading the circuit"
      : drawnBy === "none"
        ? "Your browser can't show 3D here, so this is a picture."
        : step === "failed"
          ? "The circuit did not load, so this is a picture."
          : alt;
  const state = step !== "still" ? step : drawnBy === null ? "unknown" : drawnBy === "none" ? "no-webgl" : "play";
  return (
    <div className="min-w-0" data-player={state} data-testid="home-player" ref={box}>
      <div className="relative scheme-dark aspect-[4/3] overflow-hidden rounded-[20px] bg-screen" data-testid="home-stage">
        {started && View !== null ? (
          // `isolate` keeps the view's own layers under the picture, and `inert` keeps the mouse,
          // the keyboard and a screen reader out of it, until the Block runs.
          <div className="absolute inset-0 isolate" inert={!live}>
            <Guard onFail={fail}>
              <View
                away={inView === false}
                hold={hold}
                id={name}
                onArrived={() => arrived.current()}
                onClosed={fail}
                onLive={() => setStep("live")}
                press={press}
                registry={registry}
                wasm={wasm}
              />
            </Guard>
          </div>
        ) : null}
        {live ? null : (
          <div className="absolute inset-0 bg-screen">
            {picture === null ? null : <img alt={alt} className="h-full w-full object-contain" fetchPriority="low" height={360} src={picture} width={480} />}
          </div>
        )}
      </div>
      <div className="mt-3 flex min-h-16 items-start gap-3">
        {live && press !== null ? (
          <HoldButton className={BUTTON} target={{ press: () => hold.current?.press(), release: () => hold.current?.release() }} />
        ) : state === "play" || state === "failed" ? (
          <button className={BUTTON} onClick={() => setStep("loading")} type="button">
            {state === "failed" ? "Try again" : "Play it here"}
          </button>
        ) : null}
        <p className="min-w-0 text-muted-foreground text-sm leading-normal">{says}</p>
      </div>
    </div>
  );
}
