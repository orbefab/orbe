import { cn } from "@orbe/brand/classes";
import { Component, type ReactNode, useEffect, useRef, useState } from "react";
import type { BlockView } from "./live";
import { GROUND, hasWebgl, type Scene, ScenePicture, StagePicture } from "./stage";
import { useHidden } from "./use-hidden";

/** How long nothing may arrive before the circuit counts as not loading, in ms. Each file, each
 * piece of the simulator and each message of the session starts it again, so a slow line that
 * still brings something never reaches it. */
const QUIET_MS = 30_000;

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

export interface LiveCircuitProps {
  readonly name: string;
  /** The Block's picture, or null when the build has none. */
  readonly picture: string | null;
  /** The Block's pictures of the live view, which stand in for `picture` once they are drawn. */
  readonly scene: Scene | null;
  readonly alt: string;
  readonly registry: string;
  readonly pack: string;
  readonly wasm: string;
  /** Show the picture with a play button, and load the circuit on a press. An embed does. */
  readonly onPress?: boolean;
}

declare global {
  interface Window {
    /** Play was pressed before the page ran, and the page's own script kept that. */
    orbePressed?: boolean;
  }
}

const PILL =
  "cursor-pointer rounded-full bg-screen-foreground px-[18px] pt-[9px] pb-2.5 font-semibold text-[15px] text-screen leading-normal outline-offset-3 focus-visible:outline-3 focus-visible:outline-screen-foreground";

/** The round button over the picture. A press turns it into a ring that turns until the circuit runs. */
function StartButton({ busy, onStart }: { busy: boolean; onStart: () => void }) {
  return (
    <button
      aria-label="Play the circuit"
      className="group absolute inset-0 grid size-full cursor-pointer place-items-center outline-none"
      data-busy={busy ? "" : undefined}
      data-js
      data-start
      disabled={busy}
      onClick={onStart}
      type="button"
    >
      <span className="relative grid size-16 place-items-center rounded-full bg-screen-foreground text-screen shadow-[0_4px_24px_rgba(0,0,0,0.5)] transition-transform group-focus-visible:outline-3 group-focus-visible:outline-offset-4 group-focus-visible:outline-screen-foreground group-enabled:group-hover:scale-108 group-data-busy:bg-screen-card">
        <svg aria-hidden="true" className="ml-1 size-7 fill-current group-data-busy:hidden" viewBox="0 0 24 24">
          <path d="M6 4.2v15.6a1 1 0 0 0 1.5.86l13-7.8a1 1 0 0 0 0-1.72l-13-7.8A1 1 0 0 0 6 4.2Z" />
        </svg>
        <span className="absolute inset-0 hidden animate-spin rounded-full border-4 border-screen-lift border-t-screen-foreground group-data-busy:block" />
      </span>
    </button>
  );
}

/** A Block's circuit, filling the box it is in. The page's HTML holds its picture, so a browser with
 * no script or no WebGL still shows the circuit. The picture covers the 3D view and its controls until
 * the Block runs, and comes back when it does not load, so nothing on the page moves. */
export function LiveCircuit({ name, picture, scene, alt, registry, pack, wasm, onPress = false }: LiveCircuitProps) {
  const [step, setStep] = useState<"start" | "no-webgl" | "loading" | "live" | "failed">("start");
  const [View, setView] = useState<typeof BlockView | null>(null);
  const hidden = useHidden();
  const arrived = useRef(() => {});
  const start = () => setStep(hasWebgl() ? "loading" : "no-webgl");
  useEffect(() => {
    if (!onPress || window.orbePressed === true) start();
  }, [onPress]);
  const fail = () => setStep("failed");
  const loading = step === "loading";
  useEffect(() => {
    if (!loading) return;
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
  }, [loading]);
  // A hidden tab may hold the view back, so the limit runs only while the page shows.
  useEffect(() => {
    if (!loading || hidden) return;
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
  }, [loading, hidden]);
  const live = step === "live";
  const says = { start: "", loading: "Loading the circuit", live: "", "no-webgl": "Your browser can't show 3D here, so this is a picture.", failed: "The circuit did not load, so this is a picture." }[
    step
  ];
  return (
    <div className="flex h-full min-h-0 flex-col" data-player={step} data-testid="live-circuit">
      <div className="relative min-h-0 flex-1" data-testid="block-stage">
        {(loading || live) && View !== null ? (
          // `isolate` keeps the view's own layers under the picture, and `inert` keeps the mouse,
          // the keyboard and a screen reader out of it, until the Block runs.
          <div className="absolute inset-0 isolate" inert={!live}>
            <Guard onFail={fail}>
              <View
                covered={!live}
                id={name}
                onArrived={() => arrived.current()}
                onClosed={fail}
                onLive={() => setStep("live")}
                pack={pack}
                registry={registry}
                wasm={wasm}
              />
            </Guard>
          </div>
        ) : null}
        {live ? null : (
          <div className={cn("absolute inset-0", GROUND)}>
            {scene !== null ? <ScenePicture alt={alt} of={scene} /> : picture === null ? null : <StagePicture alt={alt} src={picture} />}
            {onPress && (step === "start" || loading) ? <StartButton busy={loading} onStart={start} /> : null}
            <div className="pointer-events-none absolute inset-x-0 bottom-3 flex flex-wrap items-center justify-center gap-x-4 gap-y-2 px-4 text-center text-[15px]">
              <p role="status">{says}</p>
              {step === "failed" ? (
                <button className={cn(PILL, "pointer-events-auto")} onClick={() => setStep("loading")} type="button">
                  Try again
                </button>
              ) : null}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
