import { cn } from "@orbe/brand/classes";
import { Component, type ReactNode, useEffect, useRef, useState } from "react";
import type { SessionSource } from "@orbe/viewer";
import { type Mistake, mistakesOf } from "../mistakes";
import { BreakIt } from "./break-it";
import type { BlockView } from "./live";
import { hasWebgl, StagePicture } from "./stage";
import { useHidden } from "./use-hidden";

/** How long nothing may arrive before the circuit counts as not loading, in ms. Each file, each
 * piece of the simulator and each message of the session starts it again, so a slow line that
 * still brings something never reaches it. */
const QUIET_MS = 30_000;

/** When a circuit that still loads says so, in ms. */
const LONG_MS = 5000;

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
  readonly registry: string;
  readonly wasm: string;
  /** Show the picture with a play button, and load nothing more until a press. An embed does. */
  readonly onPress?: boolean;
}

const PILL =
  "cursor-pointer rounded-full bg-screen-foreground px-[18px] pt-[9px] pb-2.5 font-semibold text-[15px] text-screen leading-normal outline-offset-3 focus-visible:outline-3 focus-visible:outline-screen-foreground";

/** Set by the page's own script when Play is pressed before the page runs, so that press is not lost. */
declare global {
  interface Window {
    orbeEarlyPress?: boolean;
  }
}
const EARLY_PRESS = `addEventListener("click",(e)=>{const b=e.target.closest("[data-start]");if(b){window.orbeEarlyPress=true;b.dataset.busy=""}},true)`;

/** The round button over the picture. Once pressed it turns into the ring that says something is on its way. */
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
export function LiveCircuit({ name, picture, alt, registry, wasm, onPress = false }: LiveCircuitProps) {
  const [step, setStep] = useState<"start" | "no-webgl" | "loading" | "live" | "failed">("start");
  const [View, setView] = useState<typeof BlockView | null>(null);
  const [source, setSource] = useState<SessionSource | null>(null);
  const [chosen, setChosen] = useState<{ readonly mistake: Mistake | null; readonly wrong: boolean }>({ mistake: null, wrong: false });
  const mistakes = mistakesOf(name);
  const choose = (mistake: Mistake | null, wrong: boolean) => {
    // The circuit on show is the old one until the new session opens.
    if ((wrong ? mistake : null) !== (chosen.wrong ? chosen.mistake : null)) setSource(null);
    setChosen({ mistake, wrong });
  };
  // An embed offers no mistake unless its address names one, such as ?break=led-resistor.
  useEffect(() => {
    const asked = onPress ? new URLSearchParams(window.location.search).get("break") : null;
    setChosen({ mistake: mistakesOf(name).find(({ id }) => id === asked) ?? null, wrong: false });
  }, [name, onPress]);
  const hidden = useHidden();
  const arrived = useRef(() => {});
  const start = () => setStep(hasWebgl() ? "loading" : "no-webgl");
  useEffect(() => {
    if (!onPress || window.orbeEarlyPress === true || new URLSearchParams(window.location.search).get("start") === "now") start();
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
  // On a slow line the ring alone says too little.
  const [long, setLong] = useState(false);
  useEffect(() => {
    setLong(false);
    if (!loading) return;
    const timer = window.setTimeout(() => setLong(true), LONG_MS);
    return () => window.clearTimeout(timer);
  }, [loading]);
  const live = step === "live";
  const says = { start: "", loading: long && onPress ? "Still loading. The first circuit on a page takes the longest." : "Loading the circuit", live: "", "no-webgl": "Your browser can't show 3D here, so this is a picture.", failed: "The circuit did not load, so this is a picture." }[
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
                focus={chosen.mistake?.focus}
                id={name}
                mistake={chosen.wrong ? chosen.mistake : null}
                onSource={setSource}
                quiet={chosen.mistake !== null}
                onArrived={() => arrived.current()}
                onClosed={fail}
                onLive={() => setStep("live")}
                registry={registry}
                wasm={wasm}
              />
            </Guard>
          </div>
        ) : null}
        {live ? null : (
          <div className="absolute inset-0 bg-screen">
            {picture === null ? null : <StagePicture alt={alt} src={picture} />}
            {onPress && (step === "start" || loading) ? <StartButton busy={loading} onStart={start} /> : null}
            {onPress ? <script dangerouslySetInnerHTML={{ __html: EARLY_PRESS }} /> : null}
            <div className="pointer-events-none absolute inset-x-0 bottom-3 flex flex-wrap items-center justify-center gap-x-4 gap-y-2 px-4 text-center text-[15px] text-screen-muted">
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
      {live && (onPress ? chosen.mistake !== null : mistakes.length > 0) ? (
        <BreakIt choose={choose} ends={!onPress} mistake={chosen.mistake} mistakes={mistakes} source={source} wrong={chosen.wrong} />
      ) : null}
    </div>
  );
}
