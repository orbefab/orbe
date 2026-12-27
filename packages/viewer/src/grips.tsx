// Everything a person can change in a circuit, each thing once with one name and one unit: the tilt
// and the turn of the build, what stands in front of a sensor, the light, the knobs, the buttons, and
// whatever else the session can set. The tray shows as many side by side as there is room for, and
// a phone's pill shows one. The rest is in the list. All of it folds into one button.

import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack } from "@ui-sdk/react/slider";
import { Switch, SwitchThumb } from "@ui-sdk/react/switch";
import { Check, ChevronDown, ChevronUp, Hand, Lock, LockOpen, SlidersHorizontal, X } from "lucide-react";
import { type KeyboardEvent, type PointerEvent as ReactPointerEvent, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { DialPacer, knobRange, knobText } from "./dial";
import { Figures } from "./figures";
import { HoldButton } from "./hold-button";
import { useLatest } from "./hooks";
import type { Command, FrameMessage, LiveParam, Ref, Reply, SceneMessage } from "./protocol";
import { type AirName, type Gauge, airAt, airShare } from "./station";
import { caught, FLAT, type Lean, leanAngle, MOST, type Reach, type Room, type RoomState, drawnAt, luxAt, shareOf } from "./room";
import { AIR_UNIT, airText, cmText, leanWords, luxText, motionText, reachText, seenText, useRoom } from "./room-view";
import type { SessionSource } from "./session";
import { type Control, formatValue, paramControl, stepOf, worldControl } from "./world";

type Send = (command: Command) => Promise<Reply | null>;

/** One thing a person can change. `ref` tells them apart. */
export type Grip = { readonly ref: Ref; readonly name: string } & (
  | { readonly kind: "lean" }
  | { readonly kind: "turn" }
  | { readonly kind: "reach"; readonly reach: Reach }
  | { readonly kind: "motion"; readonly reach: Reach }
  | { readonly kind: "air"; readonly control: Control; readonly gauge: Gauge }
  | { readonly kind: "knob"; readonly param: LiveParam; readonly channel: number }
  | { readonly kind: "light"; readonly control: Control; readonly channel: number }
  | { readonly kind: "value"; readonly control: Control; readonly world: boolean; readonly channel: number }
  | { readonly kind: "button" }
);
type Of<K extends Grip["kind"]> = Extract<Grip, { kind: K }>;

const TURN: Ref = "@turn of the board";

/** All there is to change in `scene`: what a hand reaches first, in the order it is listed. */
export function gripsOf(scene: SceneMessage, room: Room, holds: readonly Ref[]): readonly Grip[] {
  const params = scene.params ?? [];
  const covered = new Set<string>();
  const cover = (ref: Ref, name: RegExp) => {
    for (const param of params) if (param.ref.startsWith(`${ref}.`) && name.test(param.ref.slice(ref.length + 1))) covered.add(param.ref);
  };
  const said = room.story.things ?? {};
  const named = (key: string, name: string) => said[key]?.name ?? name;
  const grips: Grip[] = [];
  if (room.tilts !== null) {
    grips.push({ kind: "lean", ref: room.tilts, name: named(room.tilts, "tilt") });
    cover(room.tilts, /^(accel|gyro)_[xyz]$/);
  }
  for (const reach of room.reaches) {
    grips.push({ kind: reach.senses === "motion" ? "motion" : "reach", ref: reach.ref, name: named(reach.ref, reach.ref.slice(1)), reach });
    cover(reach.ref, /^(distance|motion)$/);
  }
  for (const [channel, param] of params.entries()) {
    if (knobRange(param) === null) continue;
    const ref = param.ref.slice(0, -".position".length) as Ref;
    grips.push({ kind: "knob", ref, name: named(ref, ref.slice(1)), param, channel });
    covered.add(param.ref);
  }
  for (const ref of holds) grips.push({ kind: "button", ref, name: named(ref, ref.slice(1)) });
  for (const [channel, quantity] of (scene.world ?? []).entries()) {
    // Only what a part here feels.
    if (!room.air.has(quantity.name)) continue;
    const control = worldControl(quantity);
    const ref = `@${control.id}` as Ref;
    const gauge = room.station?.gauges.find(({ name }) => name === quantity.name);
    if (gauge !== undefined) {
      grips.push({ kind: "air", ref, name: named(quantity.name, control.label), control, gauge });
      continue;
    }
    grips.push(quantity.name === "light" && room.arc !== null ? { kind: "light", ref, name: named("light", "light"), control, channel } : { kind: "value", ref, name: named(quantity.name, control.label), control, world: true, channel });
  }
  for (const [channel, param] of params.entries()) {
    if (covered.has(param.ref)) continue;
    const control = paramControl(param);
    grips.push({ kind: "value", ref: param.ref as Ref, name: named(param.ref, control.label), control, world: false, channel });
  }
  if (room.tilts !== null) grips.push({ kind: "turn", ref: TURN, name: named("turn", "turn") });
  const first = room.story.first ?? [];
  const rank = ({ ref }: Grip) => {
    const at = first.findIndex((key) => key === ref || `@world-${key}` === ref);
    return at < 0 ? first.length : at;
  };
  return grips.map((grip, k) => ({ grip, k })).sort((x, y) => rank(x.grip) - rank(y.grip) || x.k - y.k).map(({ grip }) => grip);
}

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
    case "reach":
    case "motion":
      return seenText(grip.reach, room.far[grip.ref] ?? null);
    case "air":
      return airText(grip.gauge.name, room.weather[grip.gauge.name] ?? 0);
    case "light":
      return luxText(room.light ?? 0);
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
function Exact({ label, text, unit, before, put, wide = "w-9", step, testid, low = false }: { /** `fit` is as wide as what it holds. */ low?: boolean; label: string; text: string; unit: string; before?: string; put: (value: number) => void; wide?: string; step?: (by: -1 | 1) => void; testid: string }) {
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
          className={`${low ? "h-7" : "h-8"} ${wide === "fit" ? "text-left" : `${wide} text-right`} bg-transparent placeholder:text-orbe-muted placeholder:font-medium font-semibold tabular-nums text-orbe-fg outline-none`}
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
          placeholder={typed === null ? "none" : ""}
          style={wide === "fit" ? { width: `${Math.max(1, (typed ?? (text || "none")).length) + 0.4}ch` } : undefined}
          value={typed ?? text}
        />
        {unit === "" || (text === "" && typed === null) ? null : <span className={unit === "°" ? "" : "pl-1"}>{unit}</span>}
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

function KnobRow({ grip, source, send, slides = true }: { grip: Of<"knob">; source: SessionSource; send: Send; slides?: boolean }) {
  const { param, channel, name, ref } = grip;
  const [value, move] = useKnob(param, channel, source, send);
  const { low, high } = knobRange(param) as { low: number; high: number };
  const put = (share: number) => move(low + (Math.max(0, Math.min(100, share)) / 100) * (high - low));
  const text = knobText(param, value);
  return (
    <>
      {slides ? <Slide label={`Turn ${name}`} max={high} min={low} onChange={move} step={stepOf(param)} text={text} value={value} /> : null}
      <Exact label={`${name} in percent`} put={put} step={(by) => put(Number.parseFloat(text) + by)} testid={`exact-${ref.slice(1)}`} text={text.replace(/ ?%/, "")} unit="%" wide={slides ? "w-8" : "fit"} />
    </>
  );
}

/** How far away the thing in front of a sensor is. */
function ReachExact({ grip, room, wide = "w-10" }: { grip: Of<"reach">; room: Room; wide?: string }) {
  const { far } = useRoom(room);
  const { reach, name, ref } = grip;
  const mm = far[ref] ?? null;
  const put = (value: number) => {
    room.setFar(reach, value <= 0 ? null : value * 10);
  };
  return (
    <span className="flex items-center">
      <Exact label={`${name}, how far away in cm`} put={put} step={(by) => put((mm ?? 200) / 10 + by)} testid={`exact-${ref.slice(1)}`} text={mm === null ? "" : cmText(mm)} unit="cm" wide={wide} />
      <button aria-label={`Take ${name} away`} className="disabled:hidden grid size-7 shrink-0 place-items-center rounded-full text-orbe-muted enabled:hover:bg-orbe-lift enabled:hover:text-orbe-fg disabled:opacity-25" data-testid={`away-${ref.slice(1)}`} disabled={mm === null} onClick={() => room.setFar(reach, null)} title="Take it away" type="button">
        <X aria-hidden="true" className="size-3.5" />
      </button>
    </span>
  );
}

function ReachRow({ grip, room }: { grip: Of<"reach">; room: Room }) {
  const { far } = useRoom(room);
  const { reach, name, ref } = grip;
  const mm = far[ref] ?? null;
  const most = drawnAt(reach.far);
  const back = (at: number) => (at <= 40 ? at : 40 * Math.exp(at / 40 - 1));
  return (
    <>
      <Slide label={`${name}, how far away`} max={most} min={drawnAt(reach.near)} onChange={(at) => room.setFar(reach, back(at))} step={0.5} text={reachText(mm)} value={mm === null ? most : drawnAt(mm)} />
      <ReachExact grip={grip} room={room} />
    </>
  );
}

const SWITCH = "flex shrink-0 cursor-pointer items-center rounded-full bg-orbe-lift p-0.75 data-[checked]:bg-orbe-accent";

/** Whether something moves in front of a sensor. */
function MotionRow({ grip, room, low = false }: { grip: Of<"motion">; room: Room; low?: boolean }) {
  const { far } = useRoom(room);
  const moving = (far[grip.ref] ?? null) !== null;
  return (
    <>
      <Switch aria-label={`${grip.name}, something moves`} checked={moving} className={`${SWITCH} ${low ? "h-6 w-10" : "h-8 w-13"}`} data-testid={`exact-${grip.ref.slice(1)}`} onCheckedChange={(on) => room.setFar(grip.reach, on ? 0 : null)}>
        <SwitchThumb className={`block rounded-full bg-white shadow-sm ${low ? "size-4.5 data-[checked]:translate-x-4" : "size-6.5 data-[checked]:translate-x-5"}`} />
      </Switch>
      <span className="w-22 shrink-0 whitespace-nowrap text-sm font-semibold">{motionText(moving)}</span>
    </>
  );
}

function AirExact({ grip, room, wide }: { grip: Of<"air">; room: Room; wide?: string }) {
  const { gauge, control, name } = grip;
  const value = useRoom(room).weather[gauge.name] ?? 0;
  const { min = value, max = value } = control;
  const put = (next: number) => room.setWeather(gauge, Math.max(min, Math.min(max, next)));
  return <Exact label={`${name} in ${AIR_UNIT[gauge.name]}`} put={put} step={(by) => put(value + by * gauge.step)} testid={`exact-${gauge.name}`} text={String(value)} unit={AIR_UNIT[gauge.name]} wide={wide ?? (WIDEST[gauge.name])} />;
}
const WIDEST: Readonly<Record<AirName, string>> = { temperature: "w-9", humidity: "w-8", pressure: "w-14" };

function AirRow({ grip, room }: { grip: Of<"air">; room: Room }) {
  const { gauge, name } = grip;
  const value = useRoom(room).weather[gauge.name] ?? 0;
  return (
    <>
      <Slide label={name} max={1} min={0} onChange={(at) => room.setWeather(gauge, airAt(gauge, at))} step={0.005} text={airText(gauge.name, value)} value={airShare(gauge, value)} />
      <AirExact grip={grip} room={room} />
    </>
  );
}

function LightExact({ grip, room, wide }: { grip: Of<"light">; room: Room; wide?: string }) {
  const lux = useRoom(room).light ?? 0;
  const { stops, min = 0, max = 100000 } = grip.control;
  const put = (value: number) => room.setLight(Math.max(min, Math.min(max, value)));
  const step = (by: -1 | 1) => put((by > 0 ? stops.find((stop) => stop > lux) : stops.findLast((stop) => stop < lux)) ?? lux);
  return <Exact label={`${grip.name} in lux`} put={put} step={step} testid="exact-light" text={String(lux)} unit="lx" wide={wide ?? (lux >= 10000 ? "w-12" : "w-9")} />;
}

function LightRow({ grip, room }: { grip: Of<"light">; room: Room }) {
  const lux = useRoom(room).light ?? 0;
  const { arc } = room;
  if (arc === null) return null;
  return (
    <>
      <Slide label={grip.name} max={1} min={0} onChange={(at) => room.setLight(luxAt(arc, at))} step={0.01} text={luxText(lux)} value={shareOf(arc, lux)} />
      <LightExact grip={grip} room={room} />
    </>
  );
}

function TurnRow({ room, slides = true }: { room: Room; slides?: boolean }) {
  const { lean } = useRoom(room);
  const put = (turn: number) => room.hold({ ...lean, turn: Math.max(-180, Math.min(180, turn)) });
  const text = String(Math.round(lean.turn));
  return (
    <>
      {slides ? <Slide label="Turn the board on the bench, in degrees" max={180} min={-180} onChange={put} step={5} text={`${text}°`} value={lean.turn} /> : null}
      <Exact label="Turn in degrees" put={put} step={(by) => put(lean.turn + by)} testid="exact-turn" text={text} unit="°" wide={slides ? "w-9" : "fit"} />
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

/** What moves `grip`, and its exact value. */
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
    case "reach":
      return <ReachRow grip={grip} room={room} />;
    case "motion":
      return <MotionRow grip={grip} room={room} />;
    case "air":
      return <AirRow grip={grip} room={room} />;
    case "light":
      return <LightRow grip={grip} room={room} />;
    case "knob":
      return <KnobRow grip={grip} send={send} source={source} />;
    case "value":
      return <ValueRow grip={grip} send={send} source={source} />;
  }
}

/** The list of all there is to change, each with where it stands. A pick puts it in the pill. */
function GripList({ grips, now, room, source, pick, close }: { grips: readonly Grip[]; now: Ref | null; room: Room; source: SessionSource; pick: (ref: Ref, keys: boolean) => void; close: () => void }) {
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
export function GripPill({ grips, at, choose, low, fold, ...works }: Works & { grips: readonly Grip[]; at: Ref | null; choose: (ref: Ref) => void; /** A low view has no row to spare. */ low: "wide" | "narrow" | null; fold: ReactNode }) {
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
    <div aria-label="Controls" className={`relative flex min-w-0 items-center gap-1 rounded-full bg-orbe-field pr-1.5 ${low !== null ? `${low === "wide" ? "min-w-[13.5rem]" : "min-w-[17rem]"} flex-1` : "order-first w-full"}`} data-grip={grip.ref} data-testid="follow" role="group">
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
        {grip.kind === "button" ? <PressGrip className="min-h-9 flex-1 bg-orbe-lift px-3" grip={grip} send={works.send} words="Hold to press" /> : <Row {...works} grip={grip} pad={40} stacked={low === "wide"} />}
      </div>
      {fold}
      {open ? <GripList close={close} grips={grips} now={grip.ref} pick={pick} room={works.room} source={works.source} /> : null}
    </div>
  );
}

/** How wide each kind stands in the tray, in CSS px, with the gap after it. */
const WIDE: Readonly<Record<Grip["kind"], number>> = { lean: 212, reach: 104, motion: 152, air: 92, knob: 72, light: 88, button: 96, turn: 64, value: 236 };

/** As many of `grips` as fit `room` px side by side, in their own order. The one touched last is
 * always among them. */
export function traySplit(grips: readonly Grip[], at: Ref | null, room: number): { readonly shown: readonly Grip[]; readonly rest: number } {
  const wide = (list: readonly Grip[]) => list.reduce((sum, { kind, name }) => sum + Math.max(WIDE[kind], 7.2 * name.length + 26), 0);
  if (wide(grips) <= room) return { shown: grips, rest: 0 };
  const now = grips.find(({ ref }) => ref === at);
  const shown: Grip[] = now === undefined ? [] : [now];
  for (const grip of grips) {
    if (grip !== now && wide([...shown, grip]) <= room - 64) shown.push(grip);
  }
  return { shown: grips.filter((grip) => shown.includes(grip)), rest: grips.length - shown.length };
}

/** Everything to change, side by side: a name, and under it the exact value to read and to type. A
 * hand moves the thing itself on the bench. What has no place there has its slider here. */
export function TryTray({ grips, at, choose, width, fold, ...works }: Works & { grips: readonly Grip[]; at: Ref | null; choose: (ref: Ref) => void; /** The room the bar has for it, in CSS px. */ width: number; fold: ReactNode }) {
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  const { shown, rest } = traySplit(grips, at, width);
  const Chevron = open ? ChevronDown : ChevronUp;
  const { room, send, source } = works;
  const exact = (grip: Exclude<Grip, { kind: "button" }>) => {
    switch (grip.kind) {
      case "lean":
        return (
          <>
            <LeanValue room={room} stacked={false} />
            <Keep room={room} />
          </>
        );
      case "reach":
        return <ReachExact grip={grip} room={room} wide="fit" />;
      case "motion":
        return <MotionRow grip={grip} low room={room} />;
      case "air":
        return <AirExact grip={grip} room={room} wide="fit" />;
      case "light":
        return <LightExact grip={grip} room={room} wide="fit" />;
      case "knob":
        return <KnobRow grip={grip} send={send} slides={false} source={source} />;
      case "turn":
        return <TurnRow room={room} slides={false} />;
      case "value":
        return <ValueRow grip={grip} send={send} source={source} />;
    }
  };
  return (
    <div aria-label="Controls" className="relative flex min-w-0 items-stretch gap-0.5" data-testid="tray" role="group">
      {shown.map((grip) =>
        grip.kind === "button" ? (
          <PressGrip className="min-h-11 self-center bg-orbe-field px-4" grip={grip} key={grip.ref} send={send} words={grip.name} />
        ) : (
          <div style={{ minWidth: WIDE[grip.kind] - 4 }} className={`rounded-xl px-1.5 pt-0.5 ${grip.ref === at ? "bg-orbe-field" : ""}`} data-testid={`cell-${grip.ref.slice(1)}`} key={grip.ref} onPointerDownCapture={() => choose(grip.ref)}>
            <span className="block truncate px-1 text-xs font-semibold leading-4 text-orbe-muted">{grip.name}</span>
            <div className={`flex h-7 items-center gap-1 ${grip.kind === "value" ? "w-52" : ""}`}>{exact(grip)}</div>
          </div>
        ),
      )}
      {rest === 0 ? null : (
        <button aria-expanded={open} aria-haspopup="menu" aria-label={`${rest} more to change`} className="flex min-h-9 shrink-0 items-center gap-0.5 self-center rounded-full bg-orbe-field px-2.5 text-sm font-semibold hover:bg-orbe-lift aria-expanded:bg-orbe-lift" data-testid="grip-name" onClick={() => setOpen(!open)} title="Everything you can change" type="button">
          +{rest}
          <Chevron aria-hidden="true" className="size-4 text-orbe-muted" />
        </button>
      )}
      <span className="self-center">{fold}</span>
      {open ? (
        <GripList
          close={close}
          grips={grips}
          now={at}
          pick={(ref) => {
            choose(ref);
            close();
          }}
          room={room}
          source={source}
        />
      ) : null}
    </div>
  );
}

/** Folds the controls into this button and brings them back. Its dot says that something stands
 * other than as the scene has it, such as a board that is kept tilted. */
export function FoldGrips({ folded, set, room }: { folded: boolean; set: (folded: boolean) => void; room: Room }) {
  useRoom(room);
  const dot = folded && room.changed();
  const says = folded ? "Show the controls" : "Fold the controls away";
  return (
    <button aria-expanded={!folded} aria-label={dot ? `${says}. Something is changed` : says} className={`relative grid size-9 shrink-0 place-items-center rounded-full ${folded ? "bg-orbe-field text-orbe-fg hover:bg-orbe-lift" : "text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg"}`} data-testid="fold" onClick={() => set(!folded)} title={says} type="button">
      {folded ? <SlidersHorizontal aria-hidden="true" className="size-4.5" /> : <ChevronDown aria-hidden="true" className="size-5" />}
      {dot ? <span className="absolute top-0.5 right-0.5 size-2.5 rounded-full border-2 border-orbe-panel bg-orbe-accent" data-testid="fold-dot" /> : null}
    </button>
  );
}
