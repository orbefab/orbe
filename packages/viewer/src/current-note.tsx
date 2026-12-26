// What the page says while it shows the current: how to read it, the choice of styles, and a
// button that ends it. And the text for the wire under the pointer.

import { SegmentedControl, SegmentedControlItem } from "@ui-sdk/react/segmented-control";
import { X } from "lucide-react";
import { type RefObject, useEffect, useReducer } from "react";
import { CURRENT_STYLES, type CurrentStyle, type Flows, LEAST_A } from "./current-flow";
import { MOST_NUMBERS, type NumberNode } from "./current-numbers";
import { PANEL } from "./play-bar";

const SAYS: Readonly<Record<CurrentStyle, { readonly name: string; readonly says: string }>> = {
  arrows: { name: "Arrows", says: "Bigger and faster is more current." },
  light: { name: "Light", says: "Light runs the way the current goes. Brighter and faster is more." },
  stripes: { name: "Stripes", says: "The stripes slide the way the current goes. A thicker wire carries more." },
  path: { name: "Path", says: "Each drop has its thick end in front. A thicker path carries more." },
};

const SEGMENT = "grid min-h-7 place-items-center rounded-full px-2.5 text-orbe-muted hover:text-orbe-fg data-[checked]:bg-orbe-lift data-[checked]:text-orbe-fg";

/** Draws again a few times a second, which is as fast as a person reads a number. */
function useNow(ms: number): void {
  const [, again] = useReducer((count: number) => count + 1, 0);
  useEffect(() => {
    const timer = setInterval(again, ms);
    return () => clearInterval(timer);
  }, [ms]);
}

export function CurrentNote({ style, setStyle, flows, end }: { style: CurrentStyle; setStyle: (style: CurrentStyle) => void; flows: Flows; end: () => void }) {
  useNow(400);
  const states = flows.links.map((_, k) => flows.state(k));
  const quiet = flows.known && !states.some((state) => state === "flows" || state === "bursts" || state === "swings");
  const says =
    flows.links.length === 0
      ? "Nothing here is wired, so there is no current to show."
      : !flows.known
        ? "Press Play to see the current."
        : quiet
          ? "No current flows now."
          : SAYS[style].says;
  const unknown = states.some((state) => state === "data" || state === "splits");
  return (
    <div className={`${PANEL} flex w-fit max-w-full flex-col gap-1.5 rounded-orbe-bar p-1.5 text-sm`} data-testid="current-note">
      <div className="flex items-center gap-2">
        <span className="pl-2 font-semibold max-[430px]:sr-only">Current</span>
        <SegmentedControl aria-label="Show current as" className="flex rounded-full bg-orbe-field p-1 font-semibold" onValueChange={(value) => value !== null && setStyle(value)} value={style}>
          {CURRENT_STYLES.map((value) => (
            <SegmentedControlItem className={SEGMENT} data-testid={`current-${value}`} key={value} value={value}>
              {SAYS[value].name}
            </SegmentedControlItem>
          ))}
        </SegmentedControl>
        <button aria-label="Hide the current" className="ml-auto grid size-8 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg" data-testid="current-end" onClick={end} type="button">
          <X aria-hidden="true" className="size-4" />
        </button>
      </div>
      <div className="max-w-80 px-2 pb-1 text-orbe-muted" data-testid="current-says">
        {says}
        {unknown ? " Grey dots: no number is known here." : null}
      </div>
    </div>
  );
}

/** The current of link `k`, for the tip under the pointer. */
export function CurrentWords({ flows, link }: { flows: Flows; link: number }) {
  useNow(250);
  if (!flows.known) return null;
  const { line, why } = flows.words(link);
  const number = Math.abs(flows.mean[link] ?? 0) >= LEAST_A;
  return (
    <div data-testid="current-words">
      <div className={number ? "font-semibold" : ""}>{line}</div>
      {why === undefined ? null : <div className="text-orbe-muted">{why}</div>}
    </div>
  );
}

/** The numbers on the board, each with a line to its wire. The layer moves them each frame. */
export function CurrentNumbers({ nodes }: { nodes: RefObject<(NumberNode | null)[]> }) {
  return (
    <div className="pointer-events-none absolute inset-0 z-[3] overflow-hidden" data-testid="current-numbers">
      {Array.from({ length: MOST_NUMBERS }, (_, k) => (
        <div
          key={k}
          ref={(node) => {
            const [svg, chip] = [node?.firstElementChild, node?.lastElementChild];
            nodes.current[k] = node === null ? null : { chip: chip as HTMLElement, line: svg?.children[0] as SVGLineElement, dot: svg?.children[1] as SVGCircleElement };
          }}
        >
          <svg aria-hidden="true" className="absolute inset-0 size-full">
            <line stroke="#f3f2ee" strokeOpacity="0.75" strokeWidth="1.25" style={{ visibility: "hidden" }} />
            <circle fill="#f3f2ee" r="2.5" stroke="#14161b" strokeWidth="1" style={{ visibility: "hidden" }} />
          </svg>
          <div className="absolute left-0 top-0 whitespace-nowrap rounded-full bg-orbe-panel px-2 py-0.5 font-orbe text-[13px] font-semibold tabular-nums text-orbe-fg shadow-orbe" data-number="" style={{ visibility: "hidden" }} />
        </div>
      ))}
    </div>
  );
}
