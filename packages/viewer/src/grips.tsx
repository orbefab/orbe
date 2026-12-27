// Everything a person can change in a circuit, each thing once with one name and one unit: the tilt
// and the turn of the build, the block on the bench, the knobs, the buttons, and whatever else the
// session can set. The pill shows one of them, and its name opens the list of all. The tray shows
// them side by side.

import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack } from "@ui-sdk/react/slider";
import { Switch, SwitchThumb } from "@ui-sdk/react/switch";
import { Check, ChevronDown, ChevronUp, Hand, Lock, LockOpen } from "lucide-react";
import { type KeyboardEvent, type PointerEvent as ReactPointerEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { DialPacer, knobRange, knobText } from "./dial";
import { Figures } from "./figures";
import { HoldButton } from "./hold-button";
import { useLatest } from "./hooks";
import type { Command, FrameMessage, LiveParam, Ref, Reply, SceneMessage } from "./protocol";
import { caught, FLAT, type Lean, leanAngle, MOST, type Room, type RoomState } from "./room";
import { leanWords, useRoom } from "./room-view";
import type { SessionSource } from "./session";
import { type Control, formatValue, paramControl, stepOf, worldControl } from "./world";

type Send = (command: Command) => Promise<Reply | null>;

/** One thing a person can change. `ref` tells them apart. */
export type Grip = { readonly ref: Ref; readonly name: string } & (
  | { readonly kind: "lean" }
  | { readonly kind: "turn" }
  | { readonly kind: "block" }
  | { readonly kind: "knob"; readonly param: LiveParam; readonly channel: number }
  | { readonly kind: "value"; readonly control: Control; readonly world: boolean; readonly channel: number }
  | { readonly kind: "button" }
);
type Of<K extends Grip["kind"]> = Extract<Grip, { kind: K }>;

/** The kinds a hand works on the bench itself. The rest have no part there to take hold of. */
export const inReach = ({ kind }: Grip) => kind !== "turn" && kind !== "value";

const TURN: Ref = "@turn of the board";

/** All there is to change in `scene`: what a hand reaches first, in the order it is listed. */
export function gripsOf(scene: SceneMessage, room: Room, holds: readonly Ref[]): readonly Grip[] {
  const params = scene.params ?? [];
  const covered = new Set<string>();
  const cover = (ref: Ref, name: RegExp) => {
    for (const param of params) if (param.ref.startsWith(`${ref}.`) && name.test(param.ref.slice(ref.length + 1))) covered.add(param.ref);
  };
  const grips: Grip[] = [];
  if (room.tilts !== null) {
    grips.push({ kind: "lean", ref: room.tilts, name: "Tilt" });
    cover(room.tilts, /^(accel|gyro)_[xyz]$/);
  }
  if (room.hears !== null) {
    grips.push({ kind: "block", ref: room.hears.ref, name: "Block" });
    cover(room.hears.ref, /^distance$/);
  }
  for (const [channel, param] of params.entries()) {
    if (knobRange(param) === null) continue;
    const ref = param.ref.slice(0, -".position".length) as Ref;
    grips.push({ kind: "knob", ref, name: ref.slice(1), param, channel });
    covered.add(param.ref);
  }
  for (const ref of holds) grips.push({ kind: "button", ref, name: ref.slice(1) });
  if (room.tilts !== null) grips.push({ kind: "turn", ref: TURN, name: "Turn" });
  for (const [channel, quantity] of (scene.world ?? []).entries()) {
    const control = worldControl(quantity);
    // The room around the build has no part to be named after.
    grips.push({ kind: "value", ref: `@${control.id}`, name: control.label.charAt(0).toUpperCase() + control.label.slice(1), control, world: true, channel });
  }
  for (const [channel, param] of params.entries()) {
    if (covered.has(param.ref)) continue;
    const control = paramControl(param);
    grips.push({ kind: "value", ref: param.ref as Ref, name: control.label, control, world: false, channel });
  }
  return grips;
}

const cm = (mm: number) => `${(mm / 10).toFixed(1)} cm`;
/** Where the block stands, as its sensor hears it. */
export const blockText = ({ distance, placed }: RoomState) => (distance !== null ? cm(distance) : placed ? "not in front" : "aside");

const valueOf = (grip: Of<"value"> | Of<"knob">, frame: FrameMessage | null) =>
  (grip.kind === "value" && grip.world ? frame?.world?.[grip.channel] : frame?.params?.[grip.channel]) ?? (grip.kind === "knob" ? grip.param.start : grip.control.start);

const unitOf = ({ unit }: Control) => (unit === "degC" ? "°C" : unit);

/** What `grip` stands at, as the list says it. */
function textOf(grip: Grip, room: RoomState, frame: FrameMessage | null): string {
  switch (grip.kind) {
    case "lean":
      return leanWords(room.lean);
    case "turn":
      return `${Math.round(room.lean.turn)}°`;
    case "block":
      return blockText(room);
    case "knob":
      return knobText(grip.param, valueOf(grip, frame));
    case "value": {
      const value = valueOf(grip, frame);
      const { kind } = grip.control;
      const unit = unitOf(grip.control);
      return kind === "toggle" ? (value === 0 ? "off" : "on") : `${formatValue(value)}${unit === "" ? "" : ` ${unit}`}`;
    }
    case "button":
      return "";
  }
}

const ROUND = "touch-none select-none rounded-full border border-orbe-line bg-orbe-ground";

/** A round level: the dot lies where a marble would roll. A drag on it leans the build as a drag on
 * the board does, and the arrow keys lean it five degrees and leave it there. */
function LeanPad({ room, px }: { room: Room; px: number }) {
  const { lean } = useRoom(room);
  const drag = useRef<{ id: number; x: number; y: number; from: Lean } | null>(null);
  const middle = px / 2;
  const reach = middle - 8;
  const [x, y] = [middle + (lean.side / MOST) * reach, middle + (lean.front / MOST) * reach];
  const end = (event: ReactPointerEvent) => {
    if (drag.current?.id !== event.pointerId) return;
    drag.current = null;
    room.drop();
  };
  const key = (event: KeyboardEvent) => {
    const step = event.shiftKey ? 1 : 5;
    const by = { ArrowRight: [step, 0], ArrowLeft: [-step, 0], ArrowDown: [0, step], ArrowUp: [0, -step] }[event.key];
    if (event.key === "Home") room.hold(FLAT);
    else if (by === undefined) return;
    else {
      const [side, front] = [lean.side + (by[0] as number), lean.front + (by[1] as number)];
      if (Math.hypot(side, front) <= MOST + 1e-6) room.hold({ side, front, turn: lean.turn });
    }
    event.preventDefault();
    event.stopPropagation();
  };
  return (
    <button
      aria-label={`Tilt the board. ${leanWords(lean)}. The arrow keys tilt it, and Home lays it flat`}
      className={`${ROUND} relative shrink-0 cursor-grab active:cursor-grabbing`}
      data-testid="lean-pad"
      onKeyDown={key}
      onLostPointerCapture={end}
      onPointerDown={(event) => {
        if (event.button !== 0 || drag.current !== null) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        drag.current = { id: event.pointerId, x: event.clientX, y: event.clientY, from: lean };
        room.take();
      }}
      onPointerMove={(event) => {
        const now = drag.current;
        if (now === null || now.id !== event.pointerId) return;
        // The whole of a small pad is too coarse for a hand, so a drag may leave it.
        const per = MOST / 80;
        room.lean(caught(now.from.side + (event.clientX - now.x) * per, now.from.front + (event.clientY - now.y) * per, now.from.turn));
      }}
      onPointerUp={end}
      style={{ width: px, height: px }}
      type="button"
    >
      <svg aria-hidden="true" className="absolute inset-0" height={px} viewBox={`0 0 ${px} ${px}`} width={px}>
        <g className="stroke-orbe-line" fill="none" strokeWidth={1}>
          <path d={`M${middle} 4V${px - 4}M4 ${middle}H${px - 4}`} />
          <circle cx={middle} cy={middle} r={px / 5} />
        </g>
        <circle className="fill-orbe-accent" cx={x} cy={y} r={px / 8 + 1} />
      </svg>
    </button>
  );
}

/** Whether the board stays as it is held once the hand lets go. */
function Keep({ room }: { room: Room }) {
  const { kept } = useRoom(room);
  const says = kept ? "Lay the board flat" : "Keep the board tilted when you let go";
  const Icon = kept ? Lock : LockOpen;
  return (
    <button aria-label={says} aria-pressed={kept} className="grid size-9 shrink-0 place-items-center rounded-full text-orbe-muted hover:bg-orbe-lift hover:text-orbe-fg aria-pressed:bg-orbe-lift aria-pressed:text-orbe-accent" data-testid="lean-keep" onClick={() => room.keep(!kept)} title={says} type="button">
      <Icon aria-hidden="true" className="size-4" />
    </button>
  );
}

/** A value to read, and to type over. Enter or leaving it sets it, and Escape drops it. */
function Exact({ label, text, unit, before, put, wide = "w-9", step, testid, low = false }: { low?: boolean; label: string; text: string; unit: string; before?: string; put: (value: number) => void; wide?: string; step?: (by: -1 | 1) => void; testid: string }) {
  const [typed, setTyped] = useState<string | null>(null);
  const commit = () => {
    const next = typed === null || typed.trim() === "" ? Number.NaN : Number(typed.replace(",", "."));
    setTyped(null);
    if (Number.isFinite(next)) put(next);
  };
  return (
    <label className="flex shrink-0 cursor-text items-center gap-1 whitespace-nowrap rounded-lg px-1 text-sm font-semibold hover:bg-orbe-lift focus-within:bg-orbe-lift focus-within:ring-2 focus-within:ring-orbe-accent">
      {before === undefined ? null : <span className="font-medium text-orbe-muted">{before}</span>}
      <span className="flex items-center">
        <input
          aria-label={label}
          className={`${low ? "h-7" : "h-8"} ${wide} bg-transparent text-right font-semibold tabular-nums text-orbe-fg outline-none`}
          data-testid={testid}
          inputMode="decimal"
          onBlur={commit}
          onChange={(event) => setTyped(event.currentTarget.value)}
          onFocus={(event) => event.currentTarget.select()}
          onKeyDown={(event) => {
            const by = event.key === "ArrowUp" ? 1 : event.key === "ArrowDown" ? -1 : 0;
            if (event.key === "Enter") commit();
            else if (event.key === "Escape") setTyped(null);
            else if (by !== 0 && step !== undefined) {
              setTyped(null);
              step(by);
              event.preventDefault();
            }
          }}
          value={typed ?? text}
        />
        {unit === "" ? null : <span className={unit === "°" ? "" : "pl-1"}>{unit}</span>}
      </span>
    </label>
  );
}

/** How far the board leans to one side and to the front. A minus turns the word around. */
function LeanValue({ room, stacked }: { room: Room; stacked: boolean }) {
  const { lean } = useRoom(room);
  const put = (part: Partial<Lean>) => {
    const next = { ...lean, ...part };
    const over = leanAngle(next) / MOST;
    room.hold(over > 1 ? { ...next, side: next.side / over, front: next.front / over } : next);
  };
  const one = (key: "side" | "front", more: string, less: string) => {
    const value = Math.round(lean[key]);
    const sign = value < 0 ? -1 : 1;
    return (
      <Exact
        before={sign < 0 ? less : more}
        low={stacked}
        label={`Degrees down at the ${sign < 0 ? less : more}`}
        put={(typed) => put({ [key]: sign * typed })}
        step={(by) => put({ [key]: value + sign * by })}
        testid={`lean-${key}`}
        text={String(Math.abs(value))}
        unit="°"
        wide="w-5"
      />
    );
  };
  return (
    <div className={`flex shrink-0 ${stacked ? "flex-col items-end" : "items-center"}`} data-testid="lean-value">
      {one("side", "right", "left")}
      {one("front", "front", "back")}
    </div>
  );
}

const TRACK = "relative h-1.5 w-full rounded-full bg-orbe-lift";

function Slide({ label, value, min, max, step, text, onChange, onEnd }: { label: string; value: number; min: number; max: number; step: number; text: string; onChange: (value: number) => void; onEnd?: (value: number) => void }) {
  return (
    <div className="min-w-16 flex-1">
      <Slider format={() => text} max={max} min={min} onValueChange={onChange} onValueCommit={(at) => onEnd?.(at as number)} step={step} thumbAlignment="edge" value={Math.max(min, Math.min(max, value))}>
        <SliderControl className="flex h-9 w-full cursor-pointer touch-none items-center">
          <SliderTrack className={TRACK}>
            <SliderIndicator className="absolute h-full rounded-full bg-orbe-accent" />
            <SliderThumb aria-label={label} className="block size-5 rounded-full border-[5px] border-orbe-accent bg-white shadow-md has-[:focus-visible]:ring-3 has-[:focus-visible]:ring-orbe-fg" />
          </SliderTrack>
        </SliderControl>
      </Slider>
    </div>
  );
}

/** A knob's value, live as the slider moves, as a drag on the knob itself is. */
function useKnob(param: LiveParam, channel: number, source: SessionSource, send: Send): readonly [number, (value: number) => void] {
  const frame = useLatest(source);
  const shown = frame?.params?.[channel] ?? param.start;
  const pacer = useMemo(() => new DialPacer(param), [param]);
  const timer = useRef(0);
  const [, redraw] = useState(0);
  const pump = useCallback(() => {
    window.clearTimeout(timer.current);
    const wait = pacer.waits(performance.now());
    if (wait === null) return;
    if (wait > 0) {
      timer.current = window.setTimeout(pump, wait);
      return;
    }
    const command = pacer.next(performance.now());
    if (command === null) return;
    void send(command).then((reply) => {
      pacer.replied(reply);
      redraw((n) => n + 1);
      pump();
    });
  }, [pacer, send]);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const move = (value: number) => {
    if (pacer.pending === null) pacer.start(shown);
    pacer.want(value);
    pump();
    redraw((n) => n + 1);
  };
  return [pacer.pending ?? shown, move];
}

function KnobRow({ grip, source, send }: { grip: Of<"knob">; source: SessionSource; send: Send }) {
  const { param, channel, name, ref } = grip;
  const [value, move] = useKnob(param, channel, source, send);
  const { low, high } = knobRange(param) as { low: number; high: number };
  const put = (share: number) => move(low + (Math.max(0, Math.min(100, share)) / 100) * (high - low));
  const text = knobText(param, value);
  return (
    <>
      <Slide label={`Turn ${name}`} max={high} min={low} onChange={move} step={stepOf(param)} text={text} value={value} />
      <Exact label={`${name} in percent`} put={put} step={(by) => put(Number.parseFloat(text) + by)} testid={`exact-${ref.slice(1)}`} text={text.replace(/ ?%/, "")} unit="%" wide="w-8" />
    </>
  );
}

/** How far the block stands. */
function BlockRow({ room }: { room: Room }) {
  const state = useRoom(room);
  const { distance } = state;
  const put = (value: number) => room.setDistance(value * 10);
  return (
    <>
      <Slide label="How far the block is, in cm" max={30} min={2} onChange={put} step={0.5} text={blockText(state)} value={distance === null ? 30 : distance / 10} />
      {distance === null ? (
        <button className="h-8 shrink-0 whitespace-nowrap rounded-lg px-1 text-sm font-semibold text-orbe-muted hover:bg-orbe-lift hover:text-orbe-fg" data-testid="block-aside" onClick={() => put(10)} title="Put the block in front of the sensor" type="button">
          {blockText(state)}
        </button>
      ) : (
        <Exact label="How far the block is, in cm" put={put} step={(by) => put(distance / 10 + by / 2)} testid="exact-block" text={(distance / 10).toFixed(1)} unit="cm" wide="w-10" />
      )}
    </>
  );
}

function TurnRow({ room }: { room: Room }) {
  const { lean } = useRoom(room);
  const put = (turn: number) => room.hold({ ...lean, turn: Math.max(-180, Math.min(180, turn)) });
  const text = String(Math.round(lean.turn));
  return (
    <>
      <Slide label="Turn the board on the bench, in degrees" max={180} min={-180} onChange={put} step={5} text={`${text}°`} value={lean.turn} />
      <Exact label="Turn in degrees" put={put} step={(by) => put(lean.turn + by)} testid="exact-turn" text={text} unit="°" wide="w-9" />
    </>
  );
}

/** What has no part to take hold of, such as the light or the air's temperature. */
function ValueRow({ grip, source, send }: { grip: Of<"value">; source: SessionSource; send: Send }) {
  const { control, name, ref } = grip;
  const frame = useLatest(source);
  const [moved, setMoved] = useState<number | null>(null);
  const seq = useRef(0);
  const value = moved ?? valueOf(grip, frame);
  const put = (next: number) => {
    const id = ++seq.current;
    setMoved(next);
    // The next frames show it, or what the session kept when it took none of it.
    void send(control.command(next)).then(() => window.setTimeout(() => seq.current === id && setMoved(null), 200));
  };
  if (control.kind === "toggle") {
    return (
      <Switch aria-label={name} checked={value !== 0} className="ml-auto flex h-8 w-13 shrink-0 cursor-pointer items-center rounded-full bg-orbe-lift p-0.75 data-[checked]:bg-orbe-accent" onCheckedChange={(on) => put(on ? 1 : 0)}>
        <SwitchThumb className="block size-6.5 rounded-full bg-white shadow-sm data-[checked]:translate-x-5" />
      </Switch>
    );
  }
  const { stops } = control;
  const unit = unitOf(control);
  const text = formatValue(value);
  const near = stops.reduce((best, stop, k) => (Math.abs(stop - value) < Math.abs((stops[best] as number) - value) ? k : best), 0);
  const step = (by: -1 | 1) => put(control.kind === "slider" ? (stops[Math.max(0, Math.min(stops.length - 1, near + by))] as number) : value + by * (control.step ?? 1));
  return (
    <>
      {control.kind === "slider" ? (
        <Slide label={name} max={stops.length - 1} min={0} onChange={(at) => setMoved(stops[at] as number)} onEnd={(at) => put(stops[at] as number)} step={1} text={`${text} ${unit}`} value={near} />
      ) : (
        <span className="flex-1" />
      )}
      <Exact label={unit === "" ? name : `${name} in ${unit}`} put={put} step={step} testid={`exact-${ref.slice(1)}`} text={text} unit={unit} wide="w-12" />
    </>
  );
}

const HOLD = "flex min-w-0 items-center justify-center gap-1.5 rounded-full text-sm font-semibold hover:bg-orbe-lift active:bg-orbe-accent active:text-black";

function PressGrip({ grip, send, className, words }: { grip: Grip; send: Send; className: string; words: string }) {
  const target = { press: () => void send({ cmd: "press", ref: grip.ref }), release: () => void send({ cmd: "release", ref: grip.ref }) };
  return (
    <HoldButton className={`${HOLD} ${className}`} label={`Hold to press ${grip.name}`} scope={grip.ref} target={target}>
      <Hand aria-hidden="true" className="size-4 shrink-0" />
      <span className="truncate">{words}</span>
    </HoldButton>
  );
}

interface Works {
  readonly room: Room;
  readonly source: SessionSource;
  readonly send: Send;
}

/** What moves `grip`, and its exact value. The pill and the tray draw the same. */
function Row({ grip, room, source, send, pad, stacked = false }: Works & { grip: Exclude<Grip, { kind: "button" }>; pad: number; stacked?: boolean }) {
  switch (grip.kind) {
    case "lean":
      return (
        <>
          <LeanPad px={pad} room={room} />
          <LeanValue room={room} stacked={stacked} />
          <Keep room={room} />
        </>
      );
    case "turn":
      return <TurnRow room={room} />;
    case "block":
      return <BlockRow room={room} />;
    case "knob":
      return <KnobRow grip={grip} send={send} source={source} />;
    case "value":
      return <ValueRow grip={grip} send={send} source={source} />;
  }
}

/** The list of all there is to change, each with where it stands. A pick puts it in the pill. */
function GripList({ grips, now, room, source, pick, close }: { grips: readonly Grip[]; now: Ref; room: Room; source: SessionSource; pick: (ref: Ref, keys: boolean) => void; close: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  const state = useRoom(room);
  const frame = useLatest(source);
  useEffect(() => {
    box.current?.querySelector<HTMLElement>("[aria-checked=true]")?.focus();
    const away = (event: PointerEvent) => {
      // The name that opened the list closes it by itself.
      if (event.target instanceof Element && box.current?.parentElement?.contains(event.target) !== true) close();
    };
    window.addEventListener("pointerdown", away, { capture: true });
    return () => window.removeEventListener("pointerdown", away, { capture: true });
  }, [close]);
  const onKeyDown = (event: KeyboardEvent) => {
    const all = [...(box.current?.querySelectorAll<HTMLElement>("[role=menuitemradio]") ?? [])];
    const at = all.indexOf(document.activeElement as HTMLElement);
    const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: all.length - 1 }[event.key];
    if (event.key === "Escape" || event.key === "Tab") close();
    if (to !== undefined) all[(to + all.length) % all.length]?.focus();
    if (to === undefined && event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
  };
  return (
    <div aria-label="Everything you can change" className="absolute bottom-full left-0 z-30 mb-3 max-h-72 w-max min-w-64 max-w-full overflow-auto rounded-orbe-card bg-orbe-panel p-1.5 text-sm shadow-orbe" data-testid="grip-list" onKeyDown={onKeyDown} ref={box} role="menu">
      {grips.map((grip) => (
        <button aria-checked={grip.ref === now} className="flex min-h-10 w-full items-center gap-3 rounded-orbe px-2.5 text-left hover:bg-orbe-field focus-visible:bg-orbe-field focus-visible:outline-none" data-testid={`pick-${grip.kind}`} key={grip.ref} onClick={(event) => pick(grip.ref, event.detail === 0)} role="menuitemradio" type="button">
          <Check aria-hidden="true" className={`size-4 shrink-0 ${grip.ref === now ? "" : "invisible"}`} />
          <span className="min-w-0 flex-1 truncate font-semibold">{grip.name}</span>
          <span className="shrink-0 text-orbe-muted">
            <Figures>{grip.kind === "button" ? "button" : textOf(grip, state, frame)}</Figures>
          </span>
        </button>
      ))}
    </div>
  );
}

/** The one thing touched last, with its exact value. Its name opens the list of all. While a hand
 * holds it, it stays, whatever is touched on the board. */
export function GripPill({ grips, at, choose, phone, low, ...works }: Works & { grips: readonly Grip[]; at: Ref | null; choose: (ref: Ref) => void; phone: boolean; /** A low view has no row to spare, and a wide one of those has room for all in one. */ low: "wide" | "narrow" | null }) {
  const [held, setHeld] = useState<Ref | null>(null);
  const [open, setOpen] = useState(false);
  const row = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (held === null) return;
    const free = () => setHeld(null);
    for (const kind of ["pointerup", "pointercancel", "blur"]) window.addEventListener(kind, free);
    return () => {
      for (const kind of ["pointerup", "pointercancel", "blur"]) window.removeEventListener(kind, free);
    };
  }, [held]);
  const wanted = held ?? at;
  const grip = grips.find(({ ref }) => ref === wanted) ?? grips[0];
  const close = useCallback(() => setOpen(false), []);
  if (grip === undefined) return null;
  const many = grips.length > 1;
  const pick = (ref: Ref, keys: boolean) => {
    choose(ref);
    setOpen(false);
    // A keyboard goes on in the control. A finger gets no keyboard over the build.
    if (keys) window.setTimeout(() => row.current?.querySelector<HTMLElement>("input, button")?.focus());
  };
  const name = "flex min-h-9 max-w-32 shrink-0 items-center gap-1 rounded-full pl-3.5 text-sm font-semibold";
  const Chevron = open ? ChevronDown : ChevronUp;
  return (
    <div aria-label="Controls" className={`relative flex min-w-0 items-center gap-1 rounded-full bg-orbe-field pr-1.5 ${phone && low !== null ? `${low === "wide" ? "min-w-[13.5rem]" : "min-w-[17rem]"} flex-1` : phone ? "order-first w-full" : "w-[19.5rem] max-w-full"}`} data-grip={grip.ref} data-testid="follow" role="group">
      {many ? (
        <button aria-expanded={open} aria-haspopup="menu" className={`${name} pr-2 hover:bg-orbe-lift aria-expanded:bg-orbe-lift`} data-testid="grip-name" onClick={() => setOpen(!open)} title="Everything you can change" type="button">
          <span className="truncate">{grip.name}</span>
          <Chevron aria-hidden="true" className="size-4 shrink-0 text-orbe-muted" />
        </button>
      ) : (
        <span className={`${name} pr-1.5`}>
          <span className="truncate">{grip.name}</span>
        </span>
      )}
      <div className="flex min-h-10 min-w-0 flex-1 items-center justify-end gap-1.5" key={grip.ref} onPointerDownCapture={() => setHeld(grip.ref)} ref={row}>
        {grip.kind === "button" ? <PressGrip className="min-h-9 flex-1 bg-orbe-lift px-3" grip={grip} send={works.send} words="Hold to press" /> : <Row {...works} grip={grip} pad={40} stacked={phone && low === "wide"} />}
      </div>
      {open ? <GripList close={close} grips={grips} now={grip.ref} pick={pick} room={works.room} source={works.source} /> : null}
    </div>
  );
}

/** What the tilt sensor feels: g on each axis, and the turn while it turns. */
function Felt({ room }: { room: Room }) {
  const { accel, gyro } = useRoom(room);
  const row = (name: string, values: readonly number[], digits: number, unit: string) => (
    <div className="flex items-baseline gap-2 whitespace-nowrap">
      <span className="flex-1 text-orbe-muted">{name}</span>
      {values.map((value, k) => (
        <span className="w-10 text-right font-semibold" key={k}>
          <Figures>{value.toFixed(digits).replace(/^-(0(?:\.0*)?)$/, "$1")}</Figures>
        </span>
      ))}
      <span className="w-7 text-orbe-muted">{unit}</span>
    </div>
  );
  return (
    <div className="mt-1 grid gap-0.5 border-orbe-line border-t pt-2 text-sm" data-testid="felt">
      {row("The sensor feels", accel, 2, "g")}
      {row("and turns at", gyro, 0, "°/s")}
    </div>
  );
}

/** Everything to change, side by side. What a hand reaches is there at once, and the rest on
 * demand. */
export function TryTray({ grips, phone, ...works }: Works & { grips: readonly Grip[]; phone: boolean }) {
  const [more, setMore] = useState(false);
  const reach = grips.filter(inReach);
  const main = reach.length === 0 ? grips : reach;
  const rest = reach.length === 0 ? [] : grips.filter((grip) => !inReach(grip));
  const leans = grips.some(({ kind }) => kind === "lean");
  const named = "w-14 shrink-0 truncate text-sm font-semibold";
  return (
    <div className={`relative flex min-w-0 flex-wrap items-center gap-x-4 gap-y-1 ${phone ? "order-first w-full px-1" : "px-1.5"}`} data-testid="tray">
      {main.map((grip) =>
        grip.kind === "button" ? (
          <PressGrip className={`bg-orbe-field px-4 ${phone ? "min-h-12 flex-1" : "min-h-11"}`} grip={grip} key={grip.ref} send={works.send} words={grip.name} />
        ) : (
          <div className={`flex items-center gap-1.5 ${phone ? "w-full" : ""}`} key={grip.ref}>
            <span className={grip.kind === "lean" ? "shrink-0 pr-1 text-sm font-semibold" : phone ? named : "max-w-24 shrink-0 truncate text-sm font-semibold"}>{grip.name}</span>
            <div className={`flex min-w-0 items-center gap-2 ${grip.kind === "lean" ? (phone ? "flex-1" : "") : phone ? "flex-1" : "w-48"}`}>
              <Row {...works} grip={grip} pad={phone ? 72 : 56} stacked />
              {grip.kind === "lean" && phone ? <span className="flex-1" /> : null}
              {grip.kind === "lean" && phone && rest.length > 0 ? <MoreOf open={more} toggle={() => setMore(!more)} /> : null}
            </div>
          </div>
        ),
      )}
      {rest.length === 0 || (phone && leans) ? null : <MoreOf open={more} toggle={() => setMore(!more)} />}
      {more ? (
        <div className="absolute bottom-full left-0 z-30 mb-3 grid w-[21rem] max-w-full rounded-orbe-card bg-orbe-panel px-4 py-2.5 shadow-orbe" data-testid="tray-more">
          {rest.map((grip) =>
            grip.kind === "button" ? null : (
              <div className="flex min-w-0 items-center gap-2" key={grip.ref}>
                <span className="w-24 shrink-0 truncate text-sm font-semibold">{grip.name}</span>
                <Row {...works} grip={grip} pad={56} />
              </div>
            ),
          )}
          {leans ? <Felt room={works.room} /> : null}
        </div>
      ) : null}
    </div>
  );
}

function MoreOf({ open, toggle }: { open: boolean; toggle: () => void }) {
  const Chevron = open ? ChevronDown : ChevronUp;
  return (
    <button aria-expanded={open} className="flex min-h-9 shrink-0 items-center gap-1 rounded-full bg-orbe-field px-3 text-sm font-semibold hover:bg-orbe-lift aria-expanded:bg-orbe-lift" data-testid="more-grips" onClick={toggle} type="button">
      {open ? "Less" : "More"}
      <Chevron aria-hidden="true" className="size-4 text-orbe-muted" />
    </button>
  );
}
