import { HoldButton } from "@orbe/viewer/hold-button";
import { lazy, Suspense, useRef, useState } from "react";
import type { ButtonHold } from "./live";
import { Stage } from "./stage";

const BlockView = lazy(() => import("./live").then((live) => ({ default: live.BlockView })));

export interface BlockPlayerProps {
  readonly name: string;
  /** The Block's summary. No line under the stage when this is missing. */
  readonly summary?: string;
  /** The part Hold to press drives, or null when the scene places nothing pressable. */
  readonly hold: `@${string}` | null;
  readonly registry: string;
  readonly wasm: string;
}

/** One Block live in 3D, filling its frame. Its summary and Hold to press sit under it. */
export function BlockPlayer({ name, summary: rawSummary, hold: press, registry, wasm }: BlockPlayerProps) {
  const [webgl, setWebgl] = useState<boolean | null>(null);
  const hold = useRef<ButtonHold | null>(null);
  const summary = rawSummary?.trim() ?? "";
  const pressable = press !== null && webgl === true;

  return (
    <div className="flex h-full min-h-0 min-w-0 flex-col text-screen-foreground">
      <div className="min-h-0 min-w-0 flex-1" data-testid="block-stage">
        <Stage fill label="Loading the Block" onWebgl={setWebgl}>
          {() => (
            <Suspense fallback={null}>
              <BlockView hold={hold} id={name} key={name} press={press} registry={registry} wasm={wasm} />
            </Suspense>
          )}
        </Stage>
      </div>
      {webgl === false || summary === "" ? null : (
        <p className="wrap-anywhere shrink-0 px-3 pt-3 text-[15px] text-screen-muted" data-testid="block-caption">
          {summary}
        </p>
      )}
      {pressable ? (
        <div className="shrink-0 px-3 pb-3" key={name}>
          <HoldButton
            className="mt-3 cursor-pointer rounded-full px-5 py-[9px] font-semibold text-base shadow-[inset_0_0_0_1.5px_currentColor] outline-offset-3 hover:bg-current/8 focus-visible:outline-3 focus-visible:outline-current"
            target={{ press: () => hold.current?.press(), release: () => hold.current?.release() }}
          />
        </div>
      ) : null}
    </div>
  );
}
