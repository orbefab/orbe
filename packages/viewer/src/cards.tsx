// The floating cards: the shell every card shares, and what each card shows. A reading is a
// frame's field or the reply to `get`, and "missing" where neither has one.

import { ArrowLeftRight, ChevronDown, ChevronRight, Crosshair, X } from "lucide-react";
import { type CSSProperties, Fragment, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { type CardId, CARDS } from "./desk";
import { Figures } from "./figures";
import { type Traced, useGets, useLatest, useScenes } from "./hooks";
import type { Ref, SceneMessage } from "./protocol";
import { findPins, fmt, frameReadings, gotField, PART_FIELDS, PIN_ROWS, pinsToOffer, type Probe, PROBE_COLOURS, probeValue, rangeText } from "./readings";
import { instanceAt } from "./refs";
import { applyNetwork, EMPTY_NETWORK, lineTime, NETWORK_TRIMMED, type NetworkView } from "./network";
import { applyPorts, EMPTY_VIEWS, serialShown, type SerialView, type SerialViews } from "./serial";
import type { SessionSource } from "./session";

/** A count of what arrived while its card was out of sight. */
export function Badge({ count, warn = false }: { count: number; warn?: boolean }) {
  if (count <= 0) return null;
  return (
    <span className={`ml-1.5 rounded-full px-1.5 text-xs font-bold leading-normal text-black ${warn ? "bg-orbe-warn" : "bg-orbe-accent"}`} data-testid="badge">
      {count > 99 ? "99+" : count}
    </span>
  );
}

/** Whether what follows is folded. */
export function Chevron({ open }: { open: boolean }) {
  const Icon = open ? ChevronDown : ChevronRight;
  return <Icon aria-hidden="true" className="size-4 shrink-0" />;
}

/** How far a title must move before a press becomes a drag, in CSS px. */
export const DRAG_PX = 6;

/** A card: a title bar that folds it, moves it to the other rail or closes it, and a body that
 * scrolls. A click on the bar folds it. On a wide stage a drag past {@link DRAG_PX} moves the
 * card, which snaps to a rail when dropped. A header button keeps its own click. */
export function Card({
  id,
  title,
  aside,
  badge,
  folded,
  wide,
  onFold,
  onClose,
  onSwap,
  onDrop,
  nodeRef,
  className = "",
  style,
  children,
}: {
  id: CardId;
  title: ReactNode;
  /** A few quiet words at the far end of the title bar. */
  aside?: ReactNode;
  badge: number;
  folded: boolean;
  /** Two rails, so the card drags and swaps sides. */
  wide: boolean;
  onFold: () => void;
  onClose: () => void;
  onSwap: () => void;
  onDrop: (x: number, y: number) => void;
  nodeRef?: (node: HTMLElement | null) => void;
  className?: string;
  style?: CSSProperties;
  children: ReactNode;
}) {
  const [offset, setOffset] = useState<{ x: number; y: number } | null>(null);
  const drag = useRef<{ id: number; x: number; y: number; moving: boolean } | null>(null);
  const name = CARDS[id].title;
  const icon = "grid h-7 w-7 shrink-0 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg";
  const end = () => {
    drag.current = null;
    setOffset(null);
  };
  return (
    <section
      aria-label={`${name} card`}
      className={`pointer-events-auto group/card flex min-h-0 shrink flex-col overflow-hidden rounded-orbe-card bg-orbe-panel font-orbe text-orbe-fg shadow-orbe ${offset === null ? "" : "relative z-20 opacity-90"} ${className}`}
      data-card={id}
      data-state={folded ? "folded" : "open"}
      ref={nodeRef}
      style={{ ...style, transform: offset === null ? undefined : `translate(${offset.x}px, ${offset.y}px)` }}
    >
      <header
        className={`flex shrink-0 select-none items-center gap-0.5 py-1.5 pl-3.5 pr-2 text-sm text-orbe-fg ${wide ? "cursor-grab active:cursor-grabbing" : ""}`}
        onPointerCancel={end}
        onPointerDown={(event) => {
          // A narrow header does not capture the pointer, so a release outside it never ends the press.
          drag.current = null;
          if (event.button !== 0 || (event.target as HTMLElement).closest("button") !== null) return;
          if (wide) event.currentTarget.setPointerCapture(event.pointerId);
          drag.current = { id: event.pointerId, x: event.clientX, y: event.clientY, moving: false };
        }}
        onPointerMove={(event) => {
          const now = drag.current;
          if (now === null || now.id !== event.pointerId) return;
          const x = event.clientX - now.x;
          const y = event.clientY - now.y;
          if (!now.moving && x * x + y * y < DRAG_PX * DRAG_PX) return;
          now.moving = true;
          if (wide) setOffset({ x, y });
        }}
        onPointerUp={(event) => {
          const now = drag.current;
          if (now === null || now.id !== event.pointerId) return;
          const moved = now.moving;
          end();
          if (moved) {
            if (wide) onDrop(event.clientX, event.clientY);
            return;
          }
          onFold();
        }}
        style={{ touchAction: wide ? "none" : undefined }}
      >
        <button
          aria-expanded={!folded}
          aria-label={folded ? `Unfold ${name}` : `Fold ${name}`}
          className="flex min-w-0 items-center gap-1.5 py-0.5 font-semibold"
          onClick={onFold}
          type="button"
        >
          <span className="truncate">{title}</span>
          <Badge count={badge} warn={id === "warnings"} />
          <span className="text-orbe-muted">
            <Chevron open={!folded} />
          </span>
        </button>
        <span className="min-w-0 flex-1 truncate px-1 text-right text-xs text-orbe-muted">{aside}</span>
        {wide ? (
          <button aria-label={`Move ${name} to the other side`} className={`${icon} opacity-0 focus-visible:opacity-100 group-hover/card:opacity-100 pointer-coarse:opacity-100`} onClick={onSwap} title="Move to the other side, or drag the title" type="button">
            <ArrowLeftRight aria-hidden="true" className="size-4" />
          </button>
        ) : null}
        <button aria-label={`Close ${name}`} className={icon} onClick={onClose} type="button">
          <X aria-hidden="true" className="size-4" />
        </button>
      </header>
      {folded ? null : (
        // A stream keeps one height whatever text has come, so new lines never move the board.
        <div className={`min-h-14 overflow-auto overscroll-contain ${CARDS[id].stream ? "flex-[0_1_10rem]" : "flex-1"}`} style={{ touchAction: "pan-y" }}>
          {children}
        </div>
      )}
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
const SIGN_NOTE = "From the part's higher pin to its lower one, so a part that takes power reads a positive current. `orbe get` prints the engine's sign, from the first pin to the second.";

/** A field that narrows a long pin list, with how many pins it holds back. */
function PinFilter({ total, filter, setFilter, more, shown, label }: { total: number; filter: string; setFilter: (text: string) => void; more: number; shown: number; label: string }) {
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
          <span className="text-orbe-warn">missing</span> voltage, current and power: {own.ok ? "`orbe get` reads none for this part" : own.message}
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

/** Each pinned probe's colour, its value from `get`, a trace of the values read while it ran,
 * its low to high, and a × that unpins it. A probe on a part with no single reading, such as a
 * trimmer, offers the part's pins, and one of them takes the probe's place. */
export function ProbesBody({
  scene,
  probes,
  reads,
  unpin,
  repin,
  probing,
  setProbing,
}: {
  scene: SceneMessage;
  probes: readonly Probe[];
  reads: Traced;
  unpin: (ref: Ref) => void;
  repin: (from: Ref, to: Ref) => void;
  probing: boolean;
  setProbing: (on: boolean) => void;
}) {
  const { got, trace } = reads;
  const arm = (
    <button
      aria-pressed={probing}
      className={`flex items-center gap-1.5 whitespace-nowrap rounded-full px-3 py-1.5 text-sm font-semibold ${probing ? "bg-orbe-probe/15 text-orbe-probe" : "bg-orbe-field text-orbe-fg hover:bg-orbe-lift"}`}
      onClick={() => setProbing(!probing)}
      type="button"
    >
      <Crosshair aria-hidden="true" className="size-4" />
      {probing ? "Probing (P)" : "Probe (P)"}
    </button>
  );
  if (probes.length === 0) {
    return (
      <div className="flex flex-col items-start gap-3 px-3.5 pb-3.5 text-sm leading-snug">
        <span className="text-orbe-muted">No probes yet. Turn on the probe, then click or tap a pin, a breadboard hole or a part. A pin reads its voltage and a part its current, both from `orbe get`.</span>
        {arm}
      </div>
    );
  }
  return (
    <ul aria-label="Pinned probes" className="m-0 flex list-none flex-col gap-1.5 px-2 pb-2">
      {probes.map(({ ref }, k) => {
        const colour = PROBE_COLOURS[k % PROBE_COLOURS.length] ?? "var(--color-orbe-probe)";
        const reading = got.get(ref);
        const value = probeValue(reading);
        const field = value?.field ?? "v";
        const line = trace(ref, field);
        const offer = pinsToOffer(scene, ref, reading);
        return (
          <li className="flex flex-col gap-0.5 rounded-orbe bg-orbe-field/60 px-3 py-2" data-probe={ref} key={ref} title={reading !== undefined && !reading.ok ? reading.message : undefined}>
            <div className="flex items-center gap-2">
              <span className="h-2.5 w-2.5 shrink-0 rounded-full" style={{ background: colour }} />
              <span className="min-w-0 flex-1 truncate text-xs text-orbe-muted">{ref}</span>
              {offer.length > 0 ? (
                <span className="text-sm text-orbe-muted" data-testid="probe-value">
                  pick a pin
                </span>
              ) : (
                <span className={`text-base ${reading !== undefined && value === null ? "text-orbe-warn" : "text-orbe-fg"}`} data-testid="probe-value">
                  <Figures>{reading === undefined ? "…" : value === null ? "missing" : fmt(value.value, value.unit)}</Figures>
                </span>
              )}
              <button aria-label={`Unpin ${ref}`} className="grid h-6 w-6 place-items-center rounded-full text-orbe-muted hover:bg-orbe-lift hover:text-orbe-fg" onClick={() => unpin(ref)} type="button">
                <X aria-hidden="true" className="size-4" />
              </button>
            </div>
            {offer.length > 0 ? (
              <PinOffer pins={offer} refName={ref} repin={repin} />
            ) : (
              <div className="flex items-center gap-2 pl-4.5">
                <div className="min-w-0 flex-1">
                  <Trace colour={colour} height={22} values={line} />
                </div>
                <span className="shrink-0 whitespace-nowrap text-xs text-orbe-muted">{rangeText(line, value?.unit ?? "V")}</span>
              </div>
            )}
          </li>
        );
      })}
      <li className="flex items-center justify-between gap-2 px-1 pt-0.5 text-xs text-orbe-muted">
        <span>`orbe get` about every 100 ms of wall time</span>
        {arm}
      </li>
    </ul>
  );
}

/** A probe's offer of its part's pins, one of which takes its place. A part with more than
 * {@link PIN_ROWS} pins offers those a filter finds. */
function PinOffer({ refName, pins, repin }: { refName: Ref; pins: readonly string[]; repin: (from: Ref, to: Ref) => void }) {
  const [filter, setFilter] = useState("");
  const { shown, more } = findPins(pins, filter);
  return (
    <div className="flex flex-col gap-1 pl-4.5 text-xs">
      <span className="text-orbe-muted">no single reading, so probe a pin:</span>
      {pins.length > PIN_ROWS ? <PinFilter filter={filter} label={`Filter ${refName}'s pins`} more={more} setFilter={setFilter} shown={shown.length} total={pins.length} /> : null}
      <div aria-label={`Pins of ${refName}`} className="flex flex-wrap items-center gap-1" role="group">
        {shown.map((name) => (
          <button
            aria-label={`Probe ${refName}.${name}`}
            className="rounded-full border border-orbe-probe/50 px-2.5 py-0.5 text-orbe-probe hover:bg-orbe-probe/15"
            key={name}
            onClick={() => repin(refName, `${refName}.${name}` as Ref)}
            type="button"
          >
            {name}
          </button>
        ))}
      </div>
    </div>
  );
}

/** What the firmware printed, the text of each serial port on its own. A port is named once a
 * second one has sent. */
export function SerialBody({ source }: { source: SessionSource }) {
  const [views, setViews] = useState<SerialViews>(EMPTY_VIEWS);
  useEffect(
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
    <div className="flex h-full flex-col text-[0.8125rem] leading-normal text-orbe-fg" data-testid="serial">
      {sent.length === 0 ? <p className="m-0 px-3.5 pb-3 pt-1 font-orbe-mono text-orbe-muted">No serial output yet.</p> : null}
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
    <section className="flex min-h-0 flex-1 flex-col" aria-label={name ?? undefined}>
      {name === null ? null : <h3 className="m-0 px-3.5 pt-1 font-orbe-mono text-xs font-normal text-orbe-muted">{name}</h3>}
      <pre className="m-0 min-h-0 flex-1 overflow-auto whitespace-pre-wrap break-all px-3.5 pb-3 pt-1 font-orbe-mono" ref={box}>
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

interface Diagnostic {
  readonly severity?: string;
  readonly code?: string;
  readonly message?: string;
}

/** The session's diagnostics, as `orbe snapshot` lists them, read again when the count changes
 * or a new scene opens. */
export function WarningsBody({ source }: { source: SessionSource }) {
  const frame = useLatest(source);
  const count = frame?.diagnostics ?? 0;
  const scenes = useScenes(source);
  const [list, setList] = useState<readonly Diagnostic[] | null>(null);
  useEffect(() => {
    let current = true;
    void source.send({ cmd: "snapshot" }).then(
      (reply) => current && setList(reply.ok ? (((reply.data as { diagnostics?: unknown[] } | undefined)?.diagnostics ?? []) as Diagnostic[]) : []),
      () => current && setList([]),
    );
    return () => {
      current = false;
    };
  }, [count, scenes, source]);
  if (list === null) return <p className="m-0 px-3.5 pb-3.5 text-sm leading-snug text-orbe-muted">Reading `orbe snapshot`…</p>;
  if (list.length === 0) return <p className="m-0 px-3.5 pb-3.5 text-sm leading-snug text-orbe-muted">No warnings. A rating exceeded or a pin shorted lists here.</p>;
  return (
    <ul className="m-0 flex list-none flex-col gap-1.5 px-2 pb-2 text-sm leading-snug" data-testid="warnings">
      {list.map((d, k) => (
        <li className="rounded-orbe bg-orbe-warn/12 px-3 py-2" key={k}>
          {d.message ?? ""}
          <div className="mt-0.5 font-orbe-mono text-xs text-orbe-warn">{`${d.severity ?? "warning"}[${d.code ?? "?"}]`}</div>
        </li>
      ))}
    </ul>
  );
}

/** How often a tip reads `get` while the session plays, in ms of wall time. */
const TIP_READ_MS = 150;

/** What `get` reads under the probe, for its tip, read again as the session changes. */
export function useProbeRead(source: SessionSource, ref: Ref | null) {
  const refs = useMemo(() => (ref === null ? [] : [ref]), [ref]);
  return useGets(source, refs, TIP_READ_MS).get(ref ?? "@");
}
