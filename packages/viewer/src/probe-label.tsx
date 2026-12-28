// A probe on the board: its value on a label where it was pinned, with a × that takes it away. A press
// on the label shows the trace of what it read and the lowest and highest of it, or for a part with no
// single reading the pins to probe in its place.

import { X } from "lucide-react";
import { useLayoutEffect, useState } from "react";
import { PinFilter, Trace } from "./cards";
import { Figures } from "./figures";
import type { Traced } from "./hooks";
import type { Ref, SceneMessage } from "./protocol";
import { findPins, fmt, PIN_ROWS, pinsToOffer, probeValue } from "./readings";

export function ProbeLabel({ scene, probe, colour, reads, unpin, repin, place }: {
  scene: SceneMessage;
  probe: Ref;
  colour: string;
  reads: Traced;
  unpin: () => void;
  /** Puts the probe on `to` instead. */
  repin: (to: Ref) => void;
  /** Places the labels again, after this one changed size. */
  place: () => void;
}) {
  const [open, setOpen] = useState(false);
  useLayoutEffect(place);
  const reading = reads.got.get(probe);
  const value = probeValue(reading);
  const pins = pinsToOffer(scene, probe, reading);
  const line = reads.trace(probe, value?.field ?? "v");
  const say = (at: number) => fmt(at, value?.unit ?? "V");
  return (
    <div
      className="pointer-events-auto absolute max-w-72 rounded-2xl bg-orbe-panel text-xs font-semibold leading-6 text-orbe-fg pointer-coarse:leading-8"
      data-probe={probe}
      data-testid="probe-label"
      style={{ boxShadow: `inset 0 0 0 1.5px ${colour}` }}
      title={reading !== undefined && !reading.ok ? reading.message : undefined}
    >
      <div className="flex items-center whitespace-nowrap">
        <button aria-expanded={open} className="min-w-0 flex-1 truncate pl-2.5 pr-1.5 text-left" onClick={() => setOpen(!open)} type="button">
          {probe}{" "}
          {pins.length > 0 ? (
            <span className="text-orbe-muted">pick a pin</span>
          ) : (
            <span className={reading !== undefined && value === null ? "text-orbe-warn" : ""} data-testid="probe-value">
              <Figures>{reading === undefined ? "…" : value === null ? "missing" : say(value.value)}</Figures>
            </span>
          )}
        </button>
        {/* Its touch area is wider than it looks. */}
        <button aria-label={`Unpin ${probe}`} className="relative mr-2 grid size-4 shrink-0 place-items-center text-orbe-muted before:absolute before:-inset-y-2.5 before:-left-1 before:-right-4 hover:text-orbe-fg" onClick={unpin} type="button">
          <X aria-hidden="true" className="size-3.5" />
        </button>
      </div>
      {!open ? null : pins.length > 0 ? (
        <PinOffer pins={pins} probe={probe} repin={repin} />
      ) : (
        <div className="w-52 px-2.5 pb-1.5 font-normal leading-tight" data-testid="probe-trace">
          <Trace colour={colour} height={28} values={line} />
          {line.length === 0 ? null : (
            <div className="mt-1 flex justify-between gap-2 text-orbe-muted">
              <span>
                low <Figures>{say(Math.min(...line))}</Figures>
              </span>
              <span>
                high <Figures>{say(Math.max(...line))}</Figures>
              </span>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** The pins of a part with no single reading, one of which takes the probe. A part with more than
 * {@link PIN_ROWS} pins offers those a filter finds. */
function PinOffer({ probe, pins, repin }: { probe: Ref; pins: readonly string[]; repin: (to: Ref) => void }) {
  const [filter, setFilter] = useState("");
  const { shown, more } = findPins(pins, filter);
  return (
    <div className="flex max-h-48 w-max max-w-64 flex-col gap-1.5 overflow-y-auto px-2.5 pb-2">
      {pins.length > PIN_ROWS ? <PinFilter filter={filter} label={`Filter ${probe}'s pins`} more={more} setFilter={setFilter} shown={shown.length} total={pins.length} /> : null}
      <div aria-label={`Pins of ${probe}`} className="flex flex-wrap gap-1" role="group">
        {shown.map((name) => (
          <button aria-label={`Probe ${probe}.${name}`} className="min-w-8 rounded-full bg-orbe-probe/15 px-2.5 text-orbe-probe hover:bg-orbe-probe/25" key={name} onClick={() => repin(`${probe}.${name}` as Ref)} type="button">
            {name}
          </button>
        ))}
      </div>
    </div>
  );
}
