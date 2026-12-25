import { cn } from "@orbe/brand/classes";
import type { SessionSource } from "@orbe/viewer";
import { useEffect, useState } from "react";
import { amount, type Mistake, readSnapshot, told } from "../mistakes";

const FOCUS = "outline-offset-3 focus-visible:outline-3 focus-visible:outline-screen-foreground";
const PILL = cn("cursor-pointer whitespace-nowrap rounded-full bg-screen-lift px-3.5 pt-[5px] pb-1.5 font-semibold text-[15px] hover:bg-[#4a4f5c]", FOCUS);
const READ_MS = 150;

type Side = "right" | "wrong";
/** What orbe read on each side, once the person tried it. */
type Found = Partial<Record<Side, number>>;

/** Watches the button and orbe's warnings, and gives what there is to say. Nothing is said of the
 * mistake before orbe itself has raised its warnings. */
function useFound(source: SessionSource | null, mistake: Mistake | null, side: Side): Found {
  const [found, setFound] = useState<Found>({});
  useEffect(() => setFound({}), [mistake]);
  useEffect(() => {
    if (source === null || mistake === null) return;
    let channel = -1;
    let pressed = false;
    let tried = false;
    let peak = 0;
    const off = source.subscribe((message) => {
      if (message.type === "scene") channel = message.channels.switches.indexOf(`@${mistake.button}`);
      if (message.type !== "frame") return;
      const down = message.switches[channel] === 1;
      if (mistake.after === "press" ? down : pressed && !down) tried = true;
      pressed = down;
    });
    const timer = window.setInterval(() => {
      source.send({ cmd: "snapshot" }).then(
        (reply) => {
          if (!reply.ok) return;
          const { warned, value } = readSnapshot(reply.data, mistake);
          peak = Math.max(peak, value);
          if (!tried) return;
          if (mistake.meter !== undefined && (side === "right" ? peak === 0 : peak <= mistake.meter.limit)) return;
          if (side === "right" ? warned.length > 0 : !mistake.warns.every((each) => warned.includes(each))) return;
          setFound((was) => ((was[side] ?? -1) >= peak ? was : { ...was, [side]: peak }));
        },
        () => {},
      );
    }, READ_MS);
    return () => {
      off();
      window.clearInterval(timer);
    };
  }, [source, mistake, side]);
  return found;
}

/** Both readings on one scale, with the line neither may pass. */
function Meter({ mistake, found }: { mistake: Mistake; found: Found }) {
  const { meter } = mistake;
  if (meter === undefined) return null;
  const full = Math.max(meter.limit * 1.25, found.right ?? 0, found.wrong ?? 0);
  return (
    <div className="text-[14px]" data-testid="break-meter">
      <div className="flex justify-between gap-3 text-screen-muted">
        <span>{meter.label}</span>
        <span>
          <span aria-hidden="true" className="mr-1.5 inline-block h-3 w-0.5 bg-screen-foreground align-[-1px]" />
          {amount(meter.limit, meter.unit)} at most
        </span>
      </div>
      {(["right", "wrong"] as const).map((side) => {
        const value = found[side];
        const over = value !== undefined && value > meter.limit;
        return (
          <div className="mt-1.5 grid grid-cols-[132px_1fr_56px] items-center gap-2.5 max-[420px]:grid-cols-[118px_1fr_50px]" key={side}>
            <span className="truncate">{mistake[side].choice}</span>
            <span aria-hidden="true" className="relative h-3 rounded-[3px] bg-[#282b33]">
              <span
                className={cn("absolute inset-y-0 left-0 rounded-[3px] transition-[width] duration-500", over ? "bg-[#ff7a5c]" : "bg-[#7cc79a]")}
                style={{ width: `${((value ?? 0) / full) * 100}%` }}
              />
              <span className="absolute -inset-y-1 w-0.5 bg-screen-foreground transition-[left] duration-500" style={{ left: `${(meter.limit / full) * 100}%` }} />
            </span>
            <span className={cn("text-right font-semibold tabular-nums", over && "text-[#ff9a82]")}>{value === undefined ? "?" : amount(value, meter.unit)}</span>
          </div>
        );
      })}
    </div>
  );
}

export interface BreakItProps {
  readonly source: SessionSource | null;
  readonly mistakes: readonly Mistake[];
  readonly mistake: Mistake | null;
  readonly wrong: boolean;
  readonly choose: (mistake: Mistake | null, wrong: boolean) => void;
  /** The person can end it. A frame made for one mistake keeps it. */
  readonly ends: boolean;
}

/** The strip under a live circuit where a person makes a mistake on purpose and takes it back. */
export function BreakIt({ source, mistakes, mistake, wrong, choose, ends }: BreakItProps) {
  const side: Side = wrong ? "wrong" : "right";
  const found = useFound(source, mistake, side);
  if (mistake === null)
    return (
      <div className="flex flex-none flex-wrap items-center gap-2 border-screen-border border-t px-4 py-2.5 text-[15px]" data-testid="break-bar">
        <span className="mr-1 text-screen-muted">See what each part is for:</span>
        {mistakes.map((each) => (
          <button className={PILL} key={each.id} onClick={() => choose(each, false)} type="button">
            {each.name}
          </button>
        ))}
      </div>
    );
  const value = found[side];
  const way = mistake[side];
  return (
    <section aria-label={mistake.name} className="flex-none border-screen-border border-t px-4 pt-3 pb-3.5" data-break={side} data-testid="break-it">
      <div className="flex flex-wrap items-center gap-2">
        <div aria-label={mistake.name} className="inline-flex rounded-full bg-[#1f2229] p-1 font-semibold text-[15px]" role="group">
          {(["right", "wrong"] as const).map((each) => (
            <button
              aria-pressed={each === side}
              className={cn(
                "cursor-pointer whitespace-nowrap rounded-full px-3.5 pt-[5px] pb-1.5 text-screen-muted hover:text-screen-foreground aria-pressed:bg-screen-lift aria-pressed:text-screen-foreground max-[420px]:px-2 max-[420px]:text-[14px]",
                FOCUS,
              )}
              key={each}
              onClick={() => choose(mistake, each === "wrong")}
              type="button"
            >
              {mistake[each].choice}
            </button>
          ))}
        </div>
        {ends ? (
          <button
            aria-label="Done"
            className={cn("ml-auto grid size-8 cursor-pointer place-items-center rounded-full text-[22px] text-screen-muted leading-none hover:text-screen-foreground", FOCUS)}
            onClick={() => choose(null, false)}
            type="button"
          >
            ×
          </button>
        ) : null}
      </div>
      {/* As tall as the longest text, so the circuit above never moves. */}
      <div className="mt-2.5 mb-2.5 min-h-[98px] text-[15.5px] leading-[1.45] max-[560px]:min-h-[158px]">
        <p aria-live="polite" data-testid="break-says">
          {source === null ? "One moment, the circuit is changing." : value === undefined ? way.before : told(way.after, mistake, value)}
          {source === null || value === undefined || found.wrong !== undefined ? null : <strong className="font-semibold"> {mistake.next}</strong>}
        </p>
        {source === null || found.wrong === undefined ? null : (
          <p className="mt-1.5 font-semibold" data-testid="break-why">
            {mistake.why}
          </p>
        )}
      </div>
      <Meter found={found} mistake={mistake} />
      {mistake.note === undefined ? null : <p className={cn("mt-2 text-[13.5px] text-screen-muted", found.wrong === undefined && "invisible")}>{mistake.note}</p>}
    </section>
  );
}
