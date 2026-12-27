import { lazy, Suspense, useState } from "react";
import { at } from "../paths";
import { Stage } from "./stage";

const BlockView = lazy(() => import("./live").then((live) => ({ default: live.BlockView })));

export interface BlockPlayerProps {
  readonly name: string;
  /** The Block's summary. No line under the stage when this is missing. */
  readonly summary?: string;
  readonly registry: string;
  readonly wasm: string;
  /** Where Build opens when the frame is too small for it. */
  readonly buildPage?: string;
  /** The controls start folded into one button. */
  readonly folded?: boolean;
}

/** One Block live in 3D, filling its frame, with its summary under it. */
export function BlockPlayer({ name, summary: rawSummary, registry, wasm, buildPage = `${at.block(name)}?view=build`, folded = false }: BlockPlayerProps) {
  const [webgl, setWebgl] = useState<boolean | null>(null);
  const summary = rawSummary?.trim() ?? "";

  return (
    <div className="flex h-full min-h-0 min-w-0 flex-col text-screen-foreground">
      <div className="min-h-0 min-w-0 flex-1" data-testid="block-stage">
        <Stage fill label="Loading the Block" onWebgl={setWebgl}>
          {() => (
            <Suspense fallback={null}>
              <BlockView id={name} key={name} buildPage={buildPage} folded={folded} registry={registry} wasm={wasm} />
            </Suspense>
          )}
        </Stage>
      </div>
      {webgl === false || summary === "" ? null : (
        <p className="wrap-anywhere shrink-0 p-3 text-[15px] text-screen-muted" data-testid="block-caption">
          {summary}
        </p>
      )}
    </div>
  );
}
