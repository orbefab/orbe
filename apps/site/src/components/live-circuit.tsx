import { cn } from "@orbe/brand/classes";
import { HoldButton } from "@orbe/viewer/hold-button";
import { Component, type ReactNode, useEffect, useRef, useState } from "react";
import type { BlockView, ButtonHold } from "./live";
import { hasWebgl, StagePicture } from "./stage";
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
  readonly alt: string;
  /** The part Hold to press drives, or null when the scene places nothing pressable. */
  readonly hold: `@${string}` | null;
  readonly registry: string;
  readonly wasm: string;
}

const PILL =
  "cursor-pointer rounded-full bg-screen-foreground px-[18px] pt-[9px] pb-2.5 font-semibold text-[15px] text-screen leading-normal outline-offset-3 focus-visible:outline-3 focus-visible:outline-screen-foreground";

/** A Block's circuit, filling the box it is in. The page's HTML holds its picture, so a browser with
 * no script or no WebGL still shows the circuit. The picture covers the 3D view and its controls until
 * the Block runs, and comes back when it does not load, so nothing on the page moves. */
export function LiveCircuit({ name, picture, alt, hold: press, registry, wasm }: LiveCircuitProps) {
  const [step, setStep] = useState<"start" | "no-webgl" | "loading" | "live" | "failed">("start");
  const [View, setView] = useState<typeof BlockView | null>(null);
  const hidden = useHidden();
  const hold = useRef<ButtonHold | null>(null);
  const arrived = useRef(() => {});
  useEffect(() => setStep(hasWebgl() ? "loading" : "no-webgl"), []);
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
            {picture === null ? null : <StagePicture alt={alt} src={picture} />}
            <div className="absolute inset-x-0 bottom-3 flex flex-wrap items-center justify-center gap-x-4 gap-y-2 px-4 text-center text-[15px] text-screen-muted">
              <p role="status">{says}</p>
              {step === "failed" ? (
                <button className={PILL} onClick={() => setStep("loading")} type="button">
                  Try again
                </button>
              ) : null}
            </div>
          </div>
        )}
      </div>
      {press === null || step === "no-webgl" ? null : (
        // Its row is in the page's HTML, so the circuit does not move when it is ready.
        <div className="flex-none px-3 py-3 lg:px-3.5 lg:pb-3.5" data-js inert={!live}>
          <HoldButton
            className={cn(PILL, !live && "opacity-40")}
            target={{ press: () => hold.current?.press(), release: () => hold.current?.release() }}
          />
        </div>
      )}
    </div>
  );
}
