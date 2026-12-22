import { HoldButton } from "@orbe/viewer/hold-button";
import { Component, lazy, type ReactNode, Suspense, useEffect, useRef, useState } from "react";
import type { ButtonHold } from "./live";

const BlockView = lazy(() => import("./live").then((live) => ({ default: live.BlockView })));

/** What draws WebGL 2 here: a graphics card, the processor, or nothing. A browser that does not
 * name its renderer counts as a card. */
function graphics(): "card" | "processor" | "none" {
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

/** True when the visitor asked for no motion or for less data, so nothing starts by itself. */
function asksForLess(): boolean {
  const { connection } = navigator as { connection?: { saveData?: boolean } };
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches || connection?.saveData === true;
}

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

/** Keeps a player whose script does not load from taking the page down with it. */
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
  "shrink-0 border border-border px-3 py-1.5 text-sm hover:border-foreground focus-visible:[outline:2px_solid_var(--brand)] focus-visible:outline-offset-2";

/** The front page's Block. The page's HTML holds its picture, so nothing waits for the 3D view and
 * a browser with no script or no WebGL still shows the circuit. With a graphics card the Block
 * takes the picture's place and plays by itself, once the page is idle. With none, or when the
 * visitor asked for less motion or data, it starts on a click. */
export function HomePlayer({ name, picture, alt, hold: press, registry, wasm, playing }: HomePlayerProps) {
  const [can, setCan] = useState<"unknown" | "play" | "no-webgl" | "failed">("unknown");
  const [started, setStarted] = useState(false);
  const [built, setBuilt] = useState(false);
  const [away, setAway] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const hold = useRef<ButtonHold | null>(null);
  useEffect(
    () =>
      onceIdle(() => {
        const drawn = graphics();
        setCan(drawn === "none" ? "no-webgl" : "play");
        if (drawn === "card" && !asksForLess()) setStarted(true);
      }),
    [],
  );
  useEffect(() => {
    if (!built || box.current === null || typeof IntersectionObserver !== "function") return;
    const observer = new IntersectionObserver((seen) => setAway(seen.at(-1)?.isIntersecting === false));
    observer.observe(box.current);
    return () => observer.disconnect();
  }, [built]);
  const fail = () => {
    setStarted(false);
    setBuilt(false);
    setCan("failed");
  };
  const says = started
    ? built
      ? playing
      : "Loading the circuit"
    : can === "no-webgl"
      ? "Your browser can't show 3D here, so this is a picture."
      : can === "failed"
        ? "The circuit did not load, so this is a picture."
        : alt;
  return (
    <div className="min-w-0" data-player={started ? (built ? "live" : "loading") : can} data-testid="home-player" ref={box}>
      <div className="relative aspect-[4/3] overflow-hidden border border-border bg-[var(--stage,#17191c)]">
        {started ? (
          <div className="absolute inset-0">
            <Guard onFail={fail}>
              <Suspense fallback={null}>
                <BlockView away={away} hold={hold} id={name} onBuilt={() => setBuilt(true)} onClosed={fail} press={press} registry={registry} wasm={wasm} />
              </Suspense>
            </Guard>
          </div>
        ) : null}
        {built || picture === null ? null : (
          <img alt={alt} className="absolute inset-0 h-full w-full bg-[var(--stage,#17191c)] object-contain" fetchPriority="low" height={360} src={picture} width={480} />
        )}
      </div>
      <div className="mt-3 flex min-h-16 items-start gap-3">
        {started && built && press !== null ? (
          <HoldButton className={BUTTON} target={{ press: () => hold.current?.press(), release: () => hold.current?.release() }} />
        ) : !started && can === "play" ? (
          <button className={BUTTON} onClick={() => setStarted(true)} type="button">
            Play it here
          </button>
        ) : null}
        <p className="min-w-0 text-muted-foreground text-sm leading-normal">{says}</p>
      </div>
    </div>
  );
}
