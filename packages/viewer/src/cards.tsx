// The floating cards: the shell every card shares, and what each card shows. A reading is a
// frame's field or the reply to `get`, and "missing" where neither has one.

import { ArrowLeftRight, Crosshair, X } from "lucide-react";
import { Fragment, type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { type CardId, CARDS } from "./desk";
import { Figures } from "./figures";
import { type Traced, useGets, useLatest } from "./hooks";
import type { Ref, SceneMessage } from "./protocol";
import { fmt, frameReadings, gotField, PART_FIELDS, PIN_ROWS, rangeText } from "./readings";
import { instanceAt } from "./refs";
import { applyNetwork, EMPTY_NETWORK, lineTime, NETWORK_TRIMMED, type NetworkView } from "./network";
import { PANEL } from "./play-bar";
import { applyPorts, EMPTY_VIEWS, serialShown, type SerialView, type SerialViews } from "./serial";
import type { SessionSource } from "./session";

/** A count of what arrived while its card was out of sight. */
export function Badge({ count }: { count: number }) {
  if (count <= 0) return null;
  return (
    <span className="rounded-full bg-orbe-accent px-1.5 text-xs font-bold leading-normal text-black" data-testid="badge">
      {count > 99 ? "99+" : count}
    </span>
  );
}

/** How far a title must move before the card moves with it, in CSS px. */
export const DRAG_PX = 6;

/** How tall a stream's body is. Network keeps one height, and Serial takes what its text needs up to
 * the same. The body of any other card is as tall as what it holds. */
const STREAMS: Partial<Record<CardId, string>> = {
  network: "flex-[0_1_10rem] max-sm:flex-[0_1_7rem]",
  serial: "flex max-h-40 shrink flex-col max-sm:max-h-28",
};

/** Every panel: one row with its name and the × that closes it, and a body that scrolls. With `move`, a
 * drag on the row past {@link DRAG_PX} moves the card, which goes to the side it is dropped on, and a
 * button takes it to the other side. */
export function Card({ id, title, move, onClose, children }: {
  id: CardId;
  title: ReactNode;
  move?: { readonly swap: () => void; readonly drop: (x: number) => void } | undefined;
  onClose: () => void;
  children: ReactNode;
}) {
  const [offset, setOffset] = useState<{ x: number; y: number } | null>(null);
  const drag = useRef<{ id: number; x: number; y: number } | null>(null);
  const name = CARDS[id].title;
  const icon = "grid size-9 shrink-0 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg";
  const end = () => {
    drag.current = null;
    setOffset(null);
  };
  return (
    <section
      aria-label={`${name} card`}
      className={`${PANEL} group/card flex min-h-0 shrink flex-col overflow-hidden rounded-orbe-card transition-[translate,opacity] duration-150 starting:translate-y-2 starting:opacity-0 motion-reduce:transition-none ${offset === null ? "" : "relative z-20 opacity-90"}`}
      data-card={id}
      style={{ transform: offset === null ? undefined : `translate(${offset.x}px, ${offset.y}px)` }}
    >
      <header
        className={`flex shrink-0 select-none items-center py-0.5 pl-3.5 pr-1 text-sm ${move === undefined ? "" : "cursor-grab touch-none active:cursor-grabbing"}`}
        onPointerCancel={end}
        onPointerDown={(event) => {
          if (move === undefined || event.button !== 0 || (event.target as HTMLElement).closest("button") !== null) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          drag.current = { id: event.pointerId, x: event.clientX, y: event.clientY };
        }}
        onPointerMove={(event) => {
          const from = drag.current;
          if (from === null || from.id !== event.pointerId) return;
          const x = event.clientX - from.x;
          const y = event.clientY - from.y;
          if (offset !== null || Math.hypot(x, y) >= DRAG_PX) setOffset({ x, y });
        }}
        onPointerUp={(event) => {
          if (drag.current?.id !== event.pointerId) return;
          end();
          if (offset !== null) move?.drop(event.clientX);
        }}
      >
        <h2 className="m-0 min-w-0 flex-1 truncate text-sm font-semibold">{title}</h2>
        {move === undefined ? null : (
          <button aria-label={`Move ${name} to the other side`} className={`${icon} opacity-0 focus-visible:opacity-100 group-hover/card:opacity-100 pointer-coarse:opacity-100`} onClick={move.swap} title="Move to the other side, or drag the title" type="button">
            <ArrowLeftRight aria-hidden="true" className="size-4" />
          </button>
        )}
        <button aria-label={`Close ${name}`} className={icon} onClick={onClose} type="button">
          <X aria-hidden="true" className="size-4" />
        </button>
      </header>
      <div className={`min-h-0 touch-pan-y overflow-auto overscroll-contain ${STREAMS[id] ?? "flex-1"}`}>{children}</div>
    </section>
  );
}

/** A line of the last values, scaled to their own range, as wide as its box. */
export function Trace({ values, colour, height }: { values: readonly number[]; colour: string; height: number }) {
  if (values.length < 2) return <svg aria-hidden="true" className="block w-full" height={height} />;
  let low = Math.min(...values);
  let high = Math.max(...values);
  if (high - low < 1e-12) {
    low -= 0.5;
    high += 0.5;
  }
  const points = values
    .map((v, i) => `${((i / (values.length - 1)) * 100).toFixed(2)},${(height - 2 - ((v - low) / (high - low)) * (height - 4)).toFixed(2)}`)
    .join(" ");
  return (
    <svg aria-hidden="true" className="block w-full" height={height} preserveAspectRatio="none" viewBox={`0 0 100 ${height}`}>
      <polyline fill="none" points={points} stroke={colour} strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

/** A value with its trace to the left and its low to high under it. A value not read yet shows
 * as on its way, and one `get` replied without as missing. */
function TracedValue({
  value,
  pending = false,
  unit,
  trace,
  colour,
  big = false,
  testid,
}: {
  value: number | null;
  pending?: boolean;
  unit: string;
  trace: readonly number[];
  colour: string;
  big?: boolean;
  testid?: string;
}) {
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2">
      <div className="min-w-4 flex-1">
        <Trace colour={colour} height={big ? 22 : 12} values={trace} />
      </div>
      <div className={`flex shrink-0 flex-col items-end ${big ? "w-[8.5rem]" : "w-20"}`}>
        <span className={`leading-tight ${big ? "text-base" : "text-sm"} ${pending ? "text-orbe-muted" : value === null ? "text-orbe-warn" : "text-orbe-fg"}`} data-testid={testid}>
          <Figures>{pending ? "…" : value === null ? "missing" : fmt(value, unit)}</Figures>
        </span>
        {big && trace.length > 1 ? <span className="max-w-full truncate text-xs leading-tight text-orbe-muted">{rangeText(trace, unit)}</span> : null}
      </div>
    </div>
  );
}

const FIELD_COLOURS: Readonly<Record<string, string>> = { v: "var(--color-orbe-warn)", i: "var(--color-orbe-probe)", p: "#c77dff" };

/** How a part's voltage and current are signed, for their labels' tips. */
const SIGN_NOTE = "From the part's higher pin to its lower one, so a part that takes power reads a positive current.";

/** A field that narrows a long pin list, with how many pins it holds back. */
export function PinFilter({ total, filter, setFilter, more, shown, label }: { total: number; filter: string; setFilter: (text: string) => void; more: number; shown: number; label: string }) {
  return (
    <div className="flex flex-col gap-0.5">
      <input
        aria-label={label}
        className="h-9 w-full rounded-orbe border-0 bg-orbe-field px-3 text-sm text-orbe-fg placeholder:text-orbe-muted"
        data-testid="pin-filter"
        enterKeyHint="search"
        onChange={(event) => setFilter(event.target.value)}
        placeholder={`Filter ${total} pins, such as GPIO4`}
        spellCheck={false}
        type="search"
        value={filter}
      />
      {shown === 0 ? <span className="text-xs text-orbe-muted">No pin matches.</span> : null}
      {more > 0 ? <span className="text-xs text-orbe-muted" data-testid="pins-more">{`${more} more: type to narrow`}</span> : null}
    </div>
  );
}

/** The pins a filter shows of a part's `total`, as the Part card lists and reads them. */
export interface PinList {
  readonly shown: readonly string[];
  readonly more: number;
  readonly total: number;
  readonly filter: string;
  readonly setFilter: (text: string) => void;
}

/** The selected part: its voltage across, current and power from `get`, each with a trace, then
 * what frames carry, then each pin's voltage with a trace and a button that pins a probe there. A part
 * with more than {@link PIN_ROWS} pins lists those a filter finds. */
export function PartBody({ scene, source, part, pinList, reads, pin }: { scene: SceneMessage; source: SessionSource; part: Ref | null; pinList: PinList; reads: Traced; pin: (ref: Ref) => void }) {
  const pins = pinList.shown;
  const frame = useLatest(source);
  if (part === null) return <p className="m-0 px-3.5 pb-3.5 text-sm leading-snug text-orbe-muted">Click or tap a part to read it here.</p>;
  const { got, trace } = reads;
  const own = got.get(part);
  const kind = instanceAt(scene, part.slice(1).split("."))?.instance.part;
  const state = own?.ok === true ? (own.value as { state?: unknown } | null)?.state : undefined;
  const fields = PART_FIELDS.filter(({ field }) => gotField(own, field) !== null);
  const fromFrame = frameReadings(scene, frame, part);
  return (
    <div className="flex flex-col gap-2 px-3.5 pb-3.5 text-sm" data-testid="part-readings">
      <div className="flex items-baseline gap-2 text-orbe-muted">
        <span>{kind}</span>
        {typeof state === "string" ? <span className="ml-auto text-orbe-fg">{state}</span> : null}
      </div>
      {own === undefined ? <span className="text-orbe-muted">reading…</span> : null}
      {fields.map(({ field, label, unit }) => (
        <div className="flex items-center gap-2" key={field}>
          <span className="w-16 shrink-0 text-orbe-muted" title={field === "p" ? undefined : SIGN_NOTE}>
            {label}
          </span>
          <TracedValue big colour={FIELD_COLOURS[field] ?? "var(--color-orbe-muted)"} testid={`part-${field}`} trace={trace(part, field)} unit={unit} value={gotField(own, field)} />
        </div>
      ))}
      {own !== undefined && fields.length === 0 && pinList.total > 0 ? (
        <p className="m-0 text-xs text-orbe-muted" data-testid="part-pins-only">
          No single voltage, current or power. Each pin reads below, and its crosshair pins a probe on it.
        </p>
      ) : null}
      {own !== undefined && fields.length === 0 && pinList.total === 0 ? (
        <p className="m-0 rounded-orbe bg-orbe-field/60 px-3 py-2 text-xs text-orbe-muted" data-testid="part-missing">
          <span className="text-orbe-warn">missing</span> voltage, current and power: {own.ok ? "this part has none to read" : own.message}
        </p>
      ) : null}
      {fromFrame.length === 0 ? null : (
        <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 border-t border-orbe-line pt-1">
          {fromFrame.map((row) => (
            <Fragment key={row.label}>
              <dt className="text-orbe-muted">{row.label}</dt>
              <dd className={`m-0 text-right ${row.missing === true ? "text-orbe-warn" : ""}`}>
                <Figures>{row.text}</Figures>
              </dd>
            </Fragment>
          ))}
        </dl>
      )}
      {pinList.total > PIN_ROWS ? (
        <div className="border-t border-orbe-line pt-1.5">
          <PinFilter filter={pinList.filter} label={`Filter ${part}'s pins`} more={pinList.more} setFilter={pinList.setFilter} shown={pins.length} total={pinList.total} />
        </div>
      ) : null}
      {pins.length === 0 ? null : (
        <ul aria-label="Pins" className={`m-0 flex list-none flex-col p-0 pt-1 ${pinList.total > PIN_ROWS ? "" : "border-t border-orbe-line"}`}>
          {pins.map((name) => {
            const ref = `${part}.${name}` as Ref;
            const reading = got.get(ref);
            const v = gotField(reading, "v");
            return (
              <li className="flex items-center gap-2 py-0.5" key={name} title={reading !== undefined && !reading.ok ? reading.message : undefined}>
                <span className="w-[4.5rem] shrink-0 truncate text-orbe-muted" title={name}>{name}</span>
                <TracedValue colour="var(--color-orbe-muted)" pending={reading === undefined} trace={trace(ref, "v")} unit="V" value={v} />
                <button
                  aria-label={`Probe ${ref}`}
                  className="grid h-6 w-6 shrink-0 place-items-center rounded-full text-orbe-probe hover:bg-orbe-field disabled:opacity-30"
                  disabled={v === null}
                  onClick={() => pin(ref)}
                  title="Pin a probe here"
                  type="button"
                >
                  <Crosshair aria-hidden="true" className="size-4" />
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

/** A card's title row, a line of serial text and the room under the last one, in CSS px. */
const TITLE_PX = 40;
const LINE_PX = 20;
const UNDER_PX = 4;

/** How tall a stream's card is with `lines` of text. */
export const streamPx = (lines: number) => TITLE_PX + lines * LINE_PX + UNDER_PX;

/** What the firmware printed, the text of each serial port on its own. A port is named once a
 * second one has sent. It starts `lines` tall and grows with its text, and never shrinks while it
 * stays open, so nothing beside it jumps. */
export function SerialBody({ source, lines }: { source: SessionSource; lines: number }) {
  const [views, setViews] = useState<SerialViews>(EMPTY_VIEWS);
  const body = useRef<HTMLDivElement>(null);
  const [tall, setTall] = useState(0);
  useLayoutEffect(() => {
    let need = 0;
    for (const each of body.current?.querySelectorAll("h3, pre") ?? []) need += each.scrollHeight;
    setTall((now) => Math.max(now, need));
  }, [views]);
  // What it missed while closed is there from the first paint.
  useLayoutEffect(
    () =>
      source.subscribe((message) => {
        if (message.type === "scene") setViews(EMPTY_VIEWS);
        if (message.type === "frame" && message.serial !== undefined) {
          const updates = message.serial;
          setViews((current) => applyPorts(current, updates));
        }
      }),
    [source],
  );
  const sent = [...views].filter(([, view]) => view.text !== "");
  return (
    // The ports share the height evenly, and one that needs less leaves the rest to the others.
    <div
      className="grid min-h-0 shrink auto-rows-[minmax(0,max-content)] text-[0.8125rem] leading-5 text-orbe-fg"
      data-testid="serial"
      ref={body}
      style={{ height: Math.max(lines * LINE_PX + UNDER_PX, tall) }}
    >
      {sent.length === 0 ? <p className="m-0 px-3.5 font-orbe-mono text-orbe-muted">No serial output yet.</p> : null}
      {sent.map(([port, view]) => (
        <SerialPort key={port} name={sent.length > 1 ? port : null} view={view} />
      ))}
    </div>
  );
}

/** One port's text, scrolled to its end, under its name when it has one. */
function SerialPort({ name, view }: { name: string | null; view: SerialView }) {
  const box = useRef<HTMLPreElement>(null);
  useEffect(() => {
    const node = box.current;
    if (node !== null) node.scrollTop = node.scrollHeight;
  }, [view.text, view.trimmed]);
  return (
    <section className="flex min-h-0 flex-col" aria-label={name ?? undefined}>
      {name === null ? null : <h3 className="m-0 shrink-0 px-3.5 pt-1 font-orbe-mono text-xs font-normal text-orbe-muted">{name}</h3>}
      <pre className="m-0 min-h-0 overflow-auto whitespace-pre-wrap break-all px-3.5 pb-1 font-orbe-mono" ref={box}>
        {serialShown(view)}
      </pre>
    </section>
  );
}

/** What the scene's network did, each line as `orbe step` lists it, with its time. */
export function NetworkBody({ source }: { source: SessionSource }) {
  const [view, setView] = useState<NetworkView>(EMPTY_NETWORK);
  const box = useRef<HTMLDivElement>(null);
  useEffect(
    () =>
      source.subscribe((message) => {
        if (message.type === "scene") setView(EMPTY_NETWORK);
        if (message.type === "frame" && message.network !== undefined) {
          const update = message.network;
          setView((current) => applyNetwork(current, update));
        }
      }),
    [source],
  );
  useEffect(() => {
    const node = box.current;
    if (node !== null) node.scrollTop = node.scrollHeight;
  }, [view.lines, view.trimmed]);
  return (
    <div className="m-0 h-full overflow-auto px-3.5 pb-3 pt-1 font-orbe-mono text-[0.8125rem] leading-normal text-orbe-fg" data-testid="network" ref={box}>
      {view.lines.length === 0 ? (
        <span className="text-orbe-muted">No network lines yet. A scene with a network lists here what its boards do on it: joins, DHCP, DNS, HTTP and MQTT.</span>
      ) : (
        <>
          {view.trimmed ? <div className="text-orbe-muted">{NETWORK_TRIMMED}</div> : null}
          {view.lines.map((line, k) => (
            <div className="whitespace-pre-wrap break-all" data-testid="network-line" key={view.end - view.lines.length + k}>
              <span className="text-orbe-muted">{lineTime(line.t_ps)}</span> {line.text}
            </div>
          ))}
        </>
      )}
    </div>
  );
}

/** How often a tip reads `get` while the session plays, in ms of wall time. */
const TIP_READ_MS = 150;

/** What `get` reads under the probe, for its tip, read again as the session changes. */
export function useProbeRead(source: SessionSource, ref: Ref | null) {
  const refs = useMemo(() => (ref === null ? [] : [ref]), [ref]);
  return useGets(source, refs, TIP_READ_MS).get(ref ?? "@");
}
