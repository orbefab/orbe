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
  /** Fill the frame: the stage grows, and the summary and hold control sit under it. */
  readonly fill?: boolean;
}

/** One Block live in 3D. The line under the stage is the Block's summary. Hold to press drives
 * the part the page named. */
export function BlockPlayer({ name, summary: rawSummary, hold: press, registry, wasm, fill = false }: BlockPlayerProps) {
  const [webgl, setWebgl] = useState<boolean | null>(null);
  const hold = useRef<ButtonHold | null>(null);
  const summary = rawSummary?.trim() ?? "";
  const pressable = press !== null && webgl === true;

  return (
    <div className={fill ? "flex h-full min-h-0 min-w-0 flex-col" : undefined}>
      <div className={fill ? "min-h-0 min-w-0 flex-1" : undefined} data-testid="block-stage">
        <Stage fill={fill} label="Loading the Block" onWebgl={setWebgl}>
          {() => (
            <Suspense fallback={null}>
              <BlockView hold={hold} id={name} key={name} press={press} registry={registry} wasm={wasm} />
            </Suspense>
          )}
        </Stage>
      </div>
      {webgl === false || summary === "" ? null : (
        <p className={`text-muted-foreground text-sm ${fill ? "shrink-0 px-3 pt-3 break-words" : "mt-3"}`} data-testid="block-caption">
          {summary}
        </p>
      )}
      {pressable ? (
        <div className={fill ? "shrink-0 px-3 pb-3" : undefined} key={name}>
          <HoldButton
            className="mt-3 border border-border px-3 py-1.5 text-sm hover:border-foreground focus-visible:[outline:2px_solid_var(--brand)] focus-visible:outline-offset-2"
            target={{ press: () => hold.current?.press(), release: () => hold.current?.release() }}
          />
        </div>
      ) : null}
    </div>
  );
}
