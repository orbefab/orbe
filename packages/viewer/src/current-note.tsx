// What the page says while it shows the current: how to read it, a button that ends it, the numbers
// beside the board, and the words for the wire a person points at.

import { X } from "lucide-react";
import { type RefObject, useEffect, useReducer } from "react";
import { type Flows, LEAST_A } from "./current-flow";
import { MOST_NUMBERS, type NumberNode } from "./current-numbers";
import { PANEL } from "./play-bar";

/** Draws again a few times a second, which is as fast as a person reads a number. */
function useNow(ms: number): void {
  const [, again] = useReducer((count: number) => count + 1, 0);
  useEffect(() => {
    const timer = setInterval(again, ms);
    return () => clearInterval(timer);
  }, [ms]);
}

/** Its one text and its height stay the same whatever flows, so it never moves the board. On a phone
 * it steps aside for a warning, since the two would cover the board. A screen reader gets each
 * wire's current as a list. */
export function CurrentNote({ flows, phone, end }: { flows: Flows; phone: boolean; end: () => void }) {
  return (
    <>
      <div className={`${PANEL} flex w-fit max-w-full items-center gap-2 rounded-orbe-bar py-1 pl-3.5 pr-1.5 text-sm ${phone ? "[[data-testid=newest-warning]~&]:hidden" : ""}`} data-testid="current-note">
        <span className="min-w-0">Arrows show the current. Bigger and faster is more.</span>
        <button aria-label="Hide the current" className="grid size-8 shrink-0 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg" data-testid="current-end" onClick={end} title="Hide the current" type="button">
          <X aria-hidden="true" className="size-4" />
        </button>
      </div>
      <CurrentList flows={flows} />
    </>
  );
}

function CurrentList({ flows }: { flows: Flows }) {
  useNow(1000);
  return (
    <ul aria-label="Current in each wire" className="sr-only" data-testid="current-list">
      {flows.links.map(({ kind, ends }, k) => {
        if (kind !== "wire") return null;
        const { line, why } = flows.words(k);
        return <li key={k}>{flows.runs(k) ? `${line}, ${why}` : `${line}, ${ends.map((end) => end.slice(1)).join(" to ")}`}</li>;
      })}
    </ul>
  );
}

/** The current of link `k`, for the tip under the pointer. */
export function CurrentWords({ flows, link }: { flows: Flows; link: number }) {
  useNow(250);
  const { line, why } = flows.words(link);
  return (
    <div data-testid="current-words">
      <div className={Math.abs(flows.mean[link] ?? 0) >= LEAST_A ? "font-semibold" : ""}>{line}</div>
      {why === undefined ? null : <div className="text-orbe-muted">{why}</div>}
    </div>
  );
}

/** The numbers, each with a line to its wire. The layer moves them each drawn frame. */
export function CurrentNumbers({ nodes }: { nodes: RefObject<(NumberNode | null)[]> }) {
  return (
    <div aria-hidden="true" className="pointer-events-none absolute inset-0 z-[3] overflow-hidden" data-testid="current-numbers">
      {Array.from({ length: MOST_NUMBERS }, (_, k) => (
        <div
          key={k}
          ref={(node) => {
            const [svg, chip] = [node?.firstElementChild, node?.lastElementChild];
            nodes.current[k] = node === null ? null : { chip: chip as HTMLElement, line: svg?.children[0] as SVGLineElement, dot: svg?.children[1] as SVGCircleElement };
          }}
        >
          <svg className="absolute inset-0 size-full">
            <line className="stroke-orbe-fg" strokeOpacity="0.75" strokeWidth="1.25" style={{ visibility: "hidden" }} />
            <circle fill="#f3f2ee" r="2.5" stroke="#14161b" strokeWidth="1" style={{ visibility: "hidden" }} />
          </svg>
          <div className="absolute left-0 top-0 whitespace-nowrap rounded-full bg-orbe-panel px-2 py-0.5 font-orbe text-[13px] font-semibold text-orbe-fg shadow-orbe" data-number="" style={{ visibility: "hidden" }} />
        </div>
      ))}
    </div>
  );
}
