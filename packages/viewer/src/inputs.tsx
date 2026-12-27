// Everything a person can change in a circuit, in one list over the bar. Each input has one line with
// its name, a slider and its value, under the name the picture gives it. Moving the thing itself on
// the bench does the same.

import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack } from "@ui-sdk/react/slider";
import { Switch, SwitchThumb } from "@ui-sdk/react/switch";
import { Minus, MoveHorizontal, MoveVertical, Plus } from "lucide-react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { knobRange, knobText, SET_MS } from "./dial";
import type { StickBinding } from "./draw";
import { Figures } from "./figures";
import { HoldButton } from "./hold-button";
import { useLatest, useRepeat } from "./hooks";
import type { Command, FrameMessage, LiveParam, Ref, Reply, SceneMessage } from "./protocol";
import { caught, LEAN, type Lean, leanAngle, LIGHT, MOST, type Reach, type Room } from "./room";
import { leanWords, luxText, reachText, useRoom } from "./room-view";
import type { SessionSource } from "./session";
import { type Control, clean, formatValue, nearest, paramControl, paramKind, stepOf, worldControl } from "./world";

type Send = (command: Command) => Promise<Reply | null>;

/** One param of a knob, or one of the two ways a stick tilts. */
interface Way {
  readonly param: LiveParam;
  readonly channel: number;
  /** Which way of a stick it is, such as `x`. */
  readonly axis?: string;
  /** Where a stick springs back to. */
  readonly rest?: number;
}

type Kind =
  | { readonly kind: "reach"; readonly reach: Reach }
  | { readonly kind: "light" }
  | { readonly kind: "knob"; readonly ways: readonly Way[] }
  | { readonly kind: "value"; readonly control: Control; readonly world: boolean; readonly channel: number }
  | { readonly kind: "button"; readonly keys: readonly Ref[] }
  | { readonly kind: "lean" };

/** One thing a person can change, on a line of its own. */
export type Input = Kind & { readonly ref: Ref; readonly name: string };

const capital = (word: string) => word.charAt(0).toUpperCase() + word.slice(1).replaceAll("_", " ");
const holder = (ref: Ref) => (ref.includes(".") ? (ref.slice(0, ref.lastIndexOf(".")) as Ref) : ref);

/** All there is to change in `scene`, in the order the list has it. An input is called after what it
 * is, and two of the same have their names in the scene. */
export function inputsOf(scene: SceneMessage, room: Pick<Room, "reaches" | "arc" | "tilts">, sticks: readonly StickBinding[], holds: readonly Ref[]): readonly Input[] {
  const found: Input[] = room.reaches.map((reach) => ({ kind: "reach", ref: reach.ref, name: "Distance", reach }));
  const taken = new Set<Ref>(room.reaches.map(({ param }) => param.ref));
  for (const { ref } of room.tilts) for (const axis of ["x", "y", "z"]) taken.add(`${ref}.accel_${axis}`).add(`${ref}.gyro_${axis}`);
  for (const [channel, quantity] of (scene.world ?? []).entries()) {
    const control = worldControl(quantity);
    found.push(quantity.name === "light" ? { kind: "light", ref: LIGHT, name: "Light" } : { kind: "value", ref: `@${control.id}`, name: capital(quantity.name), control, world: true, channel });
  }
  for (const { name, tilts, spring } of sticks) {
    found.push({ kind: "knob", ref: `@${name}`, name: "Stick", ways: tilts.map(({ param, channel, middle }) => ({ param, channel, axis: holder(param.ref).split(".").at(-1), ...(spring ? { rest: middle } : {}) })) });
    for (const { param } of tilts) taken.add(param.ref);
  }
  for (const [channel, param] of (scene.params ?? []).entries()) {
    if (taken.has(param.ref)) continue;
    const ref = holder(param.ref);
    const control = paramControl(param);
    if (knobRange(param) !== null || control.name === "detents") found.push({ kind: "knob", ref, name: "Knob", ways: [{ param, channel }] });
    else found.push({ kind: "value", ref: param.ref, name: capital(control.name), control, world: false, channel });
  }
  // The keys of one part, such as a keypad, share a line.
  const keysOf = new Map<Ref, Ref[]>();
  for (const key of holds) keysOf.set(holder(key), [...(keysOf.get(holder(key)) ?? []), key]);
  for (const [owner, keys] of keysOf) found.push({ kind: "button", ref: owner, name: keys.length > 1 ? "Keys" : "Button", keys });
  if (room.tilts.length > 0) found.push({ kind: "lean", ref: LEAN, name: "Lean" });
  const order: readonly Kind["kind"][] = ["reach", "light", "value", "knob", "button", "lean"];
  const same = (name: string) => found.filter((each) => each.name === name).length > 1;
  // A part with two things to set, such as warmth and damp, says which one as well.
  const several = (ref: Ref) => found.filter((each) => each.kind === "value" && holder(each.ref) === ref).length > 1;
  const own = (each: Input) => {
    const part = each.kind === "value" ? holder(each.ref) : each.ref;
    return `${part.slice(1)}${each.kind === "value" && several(part) ? ` ${each.name.toLowerCase()}` : ""}`;
  };
  return found
    .map((each) => (same(each.name) ? { ...each, name: own(each) } : each))
    .sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind));
}

/** What the key `ref` says on itself: its name without what all of them share. */
function keyText(ref: Ref, keys: readonly Ref[]): string {
  const names = keys.map((key) => key.slice(key.lastIndexOf(".") + 1));
  const shared = names.every((name) => name.length > 1 && name[0] === names[0]?.[0]) ? 1 : 0;
  const own = ref.slice(ref.lastIndexOf(".") + 1 + shared);
  return { star: "*", hash: "#" }[own] ?? (own.length === 1 ? own.toUpperCase() : own);
}

/** The name of the input `ref` belongs to, as the list has it, or null for no input. */
export function calledIn(inputs: readonly Input[], ref: Ref): string | null {
  const button = inputs.find((each) => each.kind === "button" && each.keys.includes(ref));
  if (button?.kind === "button") return button.keys.length > 1 ? `${button.name} ${keyText(ref, button.keys)}` : button.name;
  const own = inputs.find((each) => each.ref === ref && each.kind !== "button");
  return own?.name ?? (ref.includes(".") ? calledIn(inputs, holder(ref)) : null);
}

/** What a slider asks for, sent as it moves: the newest value, one `set` at a time. It shows that
 * value until the session's frames do. */
function useLive(shown: number, put: (value: number) => Promise<unknown>): readonly [number, (value: number) => void] {
  const [wanted, setWanted] = useState<number | null>(null);
  const work = useRef<{ next: number | null; busy: boolean; timer: number }>({ next: null, busy: false, timer: 0 });
  const latest = useRef(put);
  latest.current = put;
  useEffect(() => () => window.clearTimeout(work.current.timer), []);
  const want = async (value: number) => {
    const { current } = work;
    window.clearTimeout(current.timer);
    setWanted(value);
    current.next = value;
    if (current.busy) return;
    current.busy = true;
    while (current.next !== null) {
      const { next } = current;
      current.next = null;
      await Promise.all([latest.current(next), new Promise((done) => window.setTimeout(done, SET_MS))]);
    }
    current.busy = false;
    current.timer = window.setTimeout(() => setWanted(null), 200);
  };
  return [wanted ?? shown, (value) => void want(value)];
}

/** Farther than any distance: no hand is in front of the sensor. */
const NOTHING = 1e6;
/** Closer steps where a hand's width matters, as the marks on the sensor's line have it, in mm. */
const reachStops = ({ near, far }: Reach): readonly number[] => {
  const all: number[] = [];
  for (let mm = near; mm <= far; mm += mm < 200 ? 10 : mm < 500 ? 20 : mm < 1000 ? 50 : 200) all.push(mm);
  return [...all, NOTHING];
};
const lightStops = ({ min = 0, max = 1e5 }: Partial<Control>, start: number): readonly number[] => {
  const all = [min, start, max];
  for (let decade = 1; decade <= max; decade *= 10) for (const digit of [1, 1.5, 2, 3, 4, 5, 6, 8]) all.push(digit * decade);
  return [...new Set(all.filter((lux) => lux >= min && lux <= max && Number.isInteger(lux)))].sort((a, b) => a - b);
};
const LEANS = Array.from({ length: MOST + 1 }, (_, k) => 2 * k - MOST);

/** One slider and its value. `hold` says when a hand takes it and lets go. */
function Slide({ label, stops, value, text, put, hold, way }: {
  label: string;
  stops: readonly number[];
  value: number;
  text: (value: number) => string;
  /** `dragged` is false for a key, which moves one step. */
  put: (value: number, dragged: boolean) => void;
  hold: (held: boolean) => void;
  /** One of the two ways a thing leans. It goes to both sides of a middle, so nothing fills up. */
  way?: "side" | "front" | undefined;
}) {
  const held = useRef<(() => void) | null>(null);
  useEffect(() => () => held.current?.(), []);
  const take = (id: number) => {
    if (held.current !== null) return;
    const end = (event?: Event) => {
      if (event instanceof PointerEvent && event.pointerId !== id) return;
      for (const kind of ["pointerup", "pointercancel", "blur"]) window.removeEventListener(kind, end);
      held.current = null;
      hold(false);
    };
    for (const kind of ["pointerup", "pointercancel", "blur"]) window.addEventListener(kind, end);
    held.current = end;
    hold(true);
  };
  const says = text(value);
  // The value keeps the width of its longest, so the slider never moves under the finger.
  const widest = [says, ...[0, 1, -2, -1].map((k) => text(stops.at(k) as number))].reduce((most, each) => (each.length > most.length ? each : most));
  return (
    <>
      <span className="flex items-center gap-2.5">
        {way === undefined ? null : way === "side" ? <MoveHorizontal aria-hidden="true" className={WAY} /> : <MoveVertical aria-hidden="true" className={WAY} />}
        <Slider className="min-w-0 flex-1" format={() => says} max={stops.length - 1} min={0} onValueChange={(at, { reason }) => put(stops[at as number] as number, reason !== "step-key")} thumbAlignment="edge" value={nearest(stops, value)}>
        <SliderControl className="flex h-9 w-full cursor-pointer touch-none items-center pointer-coarse:h-11" onPointerDown={(event) => event.button === 0 && take(event.pointerId)}>
          <SliderTrack className="relative h-1.5 w-full rounded-full bg-orbe-line">
            {way !== undefined ? <span className="absolute left-1/2 h-full w-0.5 -translate-x-1/2 bg-orbe-muted" /> : <SliderIndicator className="absolute h-full rounded-full bg-orbe-accent" />}
            <SliderThumb aria-label={label} className="block size-5 rounded-full border-[5px] border-orbe-accent bg-white shadow-md has-[:focus-visible]:ring-3 has-[:focus-visible]:ring-orbe-fg pointer-coarse:size-6" />
          </SliderTrack>
        </SliderControl>
      </Slider>
      </span>
      <Value widest={widest}>{says}</Value>
    </>
  );
}

const WAY = "size-4 shrink-0 text-orbe-muted";

/** A number stays with its unit. Words may take two lines, which leaves the slider more room. */
const glued = (text: string) => (/\d/.test(text) ? text.replaceAll(" ", "\u00a0") : text);

function Value({ children, widest = "" }: { children: string; widest?: string }) {
  return (
    <span className="w-min justify-self-end text-right font-medium text-orbe-muted">
      <span aria-hidden="true" className="block h-0 overflow-hidden">
        {glued(widest)}
      </span>
      <Figures>{glued(children)}</Figures>
    </span>
  );
}

interface Works {
  readonly room: Room;
  readonly send: Send;
  readonly frame: FrameMessage | null;
  readonly hold: (held: boolean) => void;
}

function ReachLine({ input: { name, ref, reach }, room, hold }: Works & { input: Extract<Input, { kind: "reach" }> }) {
  const mm = useRoom(room).far[ref] ?? NOTHING;
  const far = (value: number) => (value === NOTHING ? null : value);
  return (
    <Slide
      hold={(held) => {
        room.carry(held ? ref : null);
        hold(held);
      }}
      label={name}
      put={(value) => room.setFar(reach, far(value))}
      stops={reachStops(reach)}
      text={(value) => reachText(far(value))}
      value={mm}
    />
  );
}

function LightLine({ name, room, hold }: Works & { name: string }) {
  const lux = useRoom(room).light ?? 0;
  const { arc } = room;
  const [start] = useState(lux);
  return (
    <Slide
      hold={(held) => {
        room.carry(held ? LIGHT : null);
        hold(held);
      }}
      label={name}
      put={(value) => room.setLight(value)}
      stops={lightStops({ min: arc?.from, max: arc?.to }, start)}
      text={luxText}
      value={lux}
    />
  );
}

/** Leaning goes two ways, so its line has a slider for each. */
function LeanLines({ name, room, hold }: Works & { name: string }) {
  const { lean } = useRoom(room);
  const put = (part: Partial<Lean>, dragged: boolean) => {
    const next = { ...lean, ...part };
    // The build goes no farther than on edge, whichever way that is.
    const over = Math.max(1, leanAngle(next) / MOST);
    const [side, front] = [next.side / over, next.front / over];
    room.lean(dragged ? caught(side, front) : { side, front });
  };
  const held = (on: boolean) => {
    if (on) room.take();
    else room.drop();
    hold(on);
  };
  return (
    <>
      <Slide hold={held} label={`${name} to the side`} put={(side, dragged) => put({ side }, dragged)} stops={LEANS} text={(side) => leanWords({ side, front: 0 })} value={lean.side} way="side" />
      <Slide hold={held} label={`${name} to the front`} put={(front, dragged) => put({ front }, dragged)} stops={LEANS} text={(front) => leanWords({ side: 0, front })} value={lean.front} way="front" />
    </>
  );
}

const ROUND = "grid h-9 min-w-11 place-items-center rounded-full px-4 font-semibold hover:brightness-110 pointer-coarse:h-10";

function KnobLine({ way: { param, channel, axis, rest }, name, frame, send, hold }: Works & { way: Way; name: string }) {
  const [value, want] = useLive(frame?.params?.[channel] ?? param.start, (value) => send({ cmd: "set", ref: param.ref, value, ...(rest === undefined || value === rest ? {} : { rest }) }));
  const text = (at: number) => knobText(param, at);
  const label = axis === undefined ? name : `${name} ${axis}`;
  // A knob that turns on and on has no slider to fill.
  if (knobRange(param) === null) return <Steps label={label} put={want} step={stepOf(param)} text={text(value)} value={value} />;
  return (
    <Slide
      hold={(held) => {
        if (!held && rest !== undefined) want(rest);
        hold(held);
      }}
      label={label}
      put={want}
      stops={paramControl(param).stops}
      text={text}
      value={value}
      way={rest === undefined ? undefined : axis === "x" ? "side" : "front"}
    />
  );
}

function Steps({ label, value, step, text, put }: { label: string; value: number; step: number; text: string; put: (value: number) => void }) {
  const back = useRepeat(() => put(clean(value - step)));
  const on = useRepeat(() => put(clean(value + step)));
  return (
    <>
      <span className="flex min-h-11 items-center gap-2">
        <button aria-label={`${label}, one step back`} className={`${ROUND} touch-none bg-orbe-lift`} type="button" {...back}>
          <Minus aria-hidden="true" className="size-4" />
        </button>
        <button aria-label={`${label}, one step on`} className={`${ROUND} touch-none bg-orbe-lift`} type="button" {...on}>
          <Plus aria-hidden="true" className="size-4" />
        </button>
      </span>
      <Value widest="-000">{text}</Value>
    </>
  );
}

/** What has no place on the bench, such as the air's temperature. */
function ValueLine({ input: { control, name, world, channel }, frame, send, hold }: Works & { input: Extract<Input, { kind: "value" }> }) {
  const [value, want] = useLive((world ? frame?.world : frame?.params)?.[channel] ?? control.start, (next) => send(control.command(next)));
  const text = (at: number) => {
    const { unit } = control;
    if (control.kind === "toggle") return at === 0 ? "off" : "on";
    return unit === "Pa" ? `${Math.round(at / 100)} hPa` : `${formatValue(at)}${unit === "" ? "" : ` ${{ degC: "°C", "%RH": "%" }[unit] ?? unit}`}`;
  };
  if (control.kind === "slider") return <Slide hold={hold} label={name} put={want} stops={control.stops} text={text} value={value} />;
  if (control.kind === "stepper") return <Steps label={name} put={want} step={control.step ?? 1} text={text(value)} value={value} />;
  return (
    <>
      <span className="flex min-h-11 items-center">
        <Switch aria-label={name} checked={value !== 0} className="flex h-8 w-13 shrink-0 cursor-pointer items-center rounded-full bg-orbe-lift p-0.75 data-[checked]:bg-orbe-accent" onCheckedChange={(on) => want(on ? 1 : 0)}>
          <SwitchThumb className="block size-6.5 rounded-full bg-white shadow-sm data-[checked]:translate-x-5" />
        </Switch>
      </span>
      <Value widest="off">{text(value)}</Value>
    </>
  );
}

/** Buttons to hold, each by its own finger. One that is down shows it, whoever pressed it. */
const isDown = (frame: FrameMessage | null, switches: readonly Ref[], key: Ref) => frame?.switches[switches.indexOf(key)] === 1;

function ButtonLine({ input: { name, keys }, frame, send, switches }: Works & { input: Extract<Input, { kind: "button" }>; switches: readonly Ref[] }) {
  return (
    <span className={`col-span-2 min-h-11 items-center gap-1.5 py-0.5 ${keys.length > 6 ? "grid grid-cols-4" : "flex flex-wrap"}`}>
      {keys.map((ref) => (
        <HoldButton
          className={`${ROUND} ${isDown(frame, switches, ref) ? "bg-orbe-accent text-black" : "bg-orbe-lift"}`}
          key={ref}
          label={`Press ${keys.length > 1 ? `${name} ${keyText(ref, keys)}` : name}`}
          scope={ref}
          target={{ press: () => void send({ cmd: "press", ref }), release: () => void send({ cmd: "release", ref }) }}
        >
          {keys.length > 1 ? keyText(ref, keys) : "Press"}
        </HoldButton>
      ))}
    </span>
  );
}

/** The list. On a phone the other lines fade while a slider moves, so the build shows behind them. */
export function Inputs({ inputs, room, source, send, switches, fades, onEscape }: { inputs: readonly Input[]; room: Room; source: SessionSource; send: Send; switches: readonly Ref[]; fades: boolean; onEscape: () => void }) {
  const frame = useLatest(source);
  const [moving, setMoving] = useState<readonly Ref[]>([]);
  const faded = fades && moving.length > 0;
  /** What a finger has stays, a button held beside the slider too. */
  const stays = (input: Input) => moving.includes(input.ref) || (input.kind === "button" && input.keys.some((key) => isDown(frame, switches, key)));
  const line = (input: Input): ReactNode => {
    const works: Works = { room, send, frame, hold: (held) => setMoving((now) => (held ? [...now, input.ref] : now.filter((ref) => ref !== input.ref))) };
    switch (input.kind) {
      case "reach":
        return <ReachLine input={input} {...works} />;
      case "light":
        return <LightLine name={input.name} {...works} />;
      case "lean":
        return <LeanLines name={input.name} {...works} />;
      case "knob":
        return input.ways.map((way) => <KnobLine key={way.param.ref} name={input.name} way={way} {...works} />);
      case "value":
        return <ValueLine input={input} {...works} />;
      case "button":
        return <ButtonLine input={input} switches={switches} {...works} />;
    }
  };
  return (
    <div
      aria-label="Inputs"
      className={`pointer-events-auto grid max-h-full w-full grid-cols-[fit-content(7.5rem)_minmax(4.5rem,1fr)_max-content] gap-x-3.5 overflow-y-auto overscroll-contain rounded-orbe-bar py-1.5 font-orbe text-[0.9375rem] leading-tight text-orbe-fg transition-colors duration-150 ${faded ? "" : "bg-orbe-panel shadow-orbe"}`}
      data-faded={faded}
      data-testid="inputs"
      // The slider takes a first finger only, and here each finger has its own thing to move.
      onPointerDownCapture={({ nativeEvent }) => void Object.defineProperty(nativeEvent, "isPrimary", { value: true })}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.stopPropagation();
        onEscape();
      }}
      role="group"
    >
      {inputs.map((input) => (
        <div
          className={`col-span-3 grid grid-cols-subgrid items-center px-3.5 transition-opacity duration-150 ${!faded ? "" : stays(input) ? "rounded-orbe-bar bg-orbe-panel shadow-orbe" : "opacity-0"}`}
          data-kind={input.kind}
          data-testid="input"
          key={`${input.kind} ${input.ref}`}
        >
          <span className="min-w-0 py-1 wrap-anywhere font-semibold" style={input.kind === "lean" || (input.kind === "knob" && input.ways.length > 1) ? { gridRow: "span 2" } : undefined} title={input.name}>
            {input.name}
          </span>
          {line(input)}
        </div>
      ))}
    </div>
  );
}
