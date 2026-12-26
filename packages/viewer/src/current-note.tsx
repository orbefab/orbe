// What the page says while it shows the current: how to read the look, the choice of looks, and a
// button that ends it. And the text for the wire under the pointer.

import { SegmentedControl, SegmentedControlItem } from "@ui-sdk/react/segmented-control";
import { X } from "lucide-react";
import { useEffect, useReducer } from "react";
import { type CurrentLook, type Flows, LEAST_A } from "./current-flow";
import { PANEL } from "./play-bar";

const LOOKS: readonly { readonly look: CurrentLook; readonly name: string; readonly says: string }[] = [
  { look: "arrows", name: "Arrows", says: "Arrows go from plus to minus. More current, faster and bigger." },
  { look: "map", name: "Map", says: "Current goes the way the arrows point. A thicker line carries more." },
  { look: "numbers", name: "Numbers", says: "The current in each path, on average." },
];

const SEGMENT = "grid min-h-7 place-items-center rounded-full px-2.5 text-orbe-muted hover:text-orbe-fg data-[checked]:bg-orbe-lift data-[checked]:text-orbe-fg";

/** Draws again a few times a second, which is as fast as a person reads a number. */
function useNow(ms: number): void {
  const [, again] = useReducer((count: number) => count + 1, 0);
  useEffect(() => {
    const timer = setInterval(again, ms);
    return () => clearInterval(timer);
  }, [ms]);
}

export function CurrentNote({ look, setLook, flows, end }: { look: CurrentLook; setLook: (look: CurrentLook) => void; flows: Flows; end: () => void }) {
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
          : LOOKS.find((each) => each.look === look)?.says;
  const unknown = look !== "numbers" && states.some((state) => state === "data" || state === "splits");
  return (
    <div className={`${PANEL} flex w-fit max-w-full flex-col gap-1.5 rounded-orbe-bar p-1.5 text-sm`} data-testid="current-note">
      <div className="flex items-center gap-2">
        <span className="pl-2 font-semibold">Current</span>
        <SegmentedControl aria-label="Show current as" className="flex rounded-full bg-orbe-field p-1 font-semibold" onValueChange={(value) => value !== null && setLook(value)} value={look}>
          {LOOKS.map(({ look: value, name }) => (
            <SegmentedControlItem className={SEGMENT} data-testid={`current-${value}`} key={value} value={value}>
              {name}
            </SegmentedControlItem>
          ))}
        </SegmentedControl>
        <button aria-label="Hide the current" className="ml-auto grid size-8 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg" data-testid="current-end" onClick={end} type="button">
          <X aria-hidden="true" className="size-4" />
        </button>
      </div>
      <div className="max-w-80 px-2 pb-1 text-orbe-muted" data-testid="current-says">
        {says}
        {unknown ? " Grey dots: point at them to see why there is no number." : null}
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
