// Everything a person can change in a circuit, in one list over the bar: a line for each input with
// its name, its slider, switch or keys, and its value. All of it comes from the params of the scene's
// parts and from its world. Turning the knob itself in the picture does the same.

import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack } from "@ui-sdk/react/slider";
import { Switch, SwitchThumb } from "@ui-sdk/react/switch";
import { ChevronDown, Hand, Minus, MoveHorizontal, MoveVertical, Plus, RotateCcw } from "lucide-react";
import { type MouseEvent, type RefObject, useEffect, useRef, useState } from "react";
import { SET_MS } from "./dial";
import { Figures } from "./figures";
import { HoldButton } from "./hold-button";
import { useLatest, useRepeat } from "./hooks";
import { holdsOf } from "./play-bar";
import type { Command, FrameMessage, Ref, Reply, SceneMessage } from "./protocol";
import type { SessionSource } from "./session";
import { FLAT, type Lean, leanTo, MOST, Tilt } from "./tilt";
import { type Control, nearest, paramControl, sayValue, stepValue, worldControl } from "./world";

type Send = (command: Command) => Promise<Reply | null>;

/** One value a line sets. */
interface Setting {
  readonly control: Control;
  /** Its place in a frame's `world` or `params`. */
  readonly from: "world" | "params";
  readonly channel: number;
  /** The middle a stick springs back to. */
  readonly rest?: number;
}

/** One thing a person can change. */
export interface Input {
  readonly ref: Ref;
  readonly name: string;
  readonly settings?: readonly Setting[];
  /** The buttons of one part, such as a keypad's keys. */
  readonly keys?: readonly Ref[];
  readonly tilt?: Tilt;
}

const holder = (ref: Ref) => (ref.includes(".") ? (ref.slice(0, ref.lastIndexOf(".")) as Ref) : ref);
const capital = (word: string) => word.charAt(0).toUpperCase() + word.slice(1).replaceAll("_", " ");

/** Every input of `scene`, in the order the list has them. Each is called after what it is, and two of
 * the same after their parts. */
export function inputsOf(scene: SceneMessage): readonly Input[] {
  const values: Input[] = [];
  const knobs: Input[] = [];
  const air: Input[] = [];
  for (const [channel, quantity] of (scene.world ?? []).entries()) {
    const control = worldControl(quantity);
    // The scene doesn't say which part feels the air, and a chip may do so only on the side, as a tilt
    // chip has a thermometer. So the air comes last.
    (quantity.name === "light" ? values : air).push({ ref: `@${control.id}`, name: capital(quantity.name), settings: [{ control, from: "world", channel }] });
  }
  // A param that turns a node of the drawing is a knob, and two that spring back on one node a stick.
  const turned = new Set<number>();
  const springs = new Map<string, Set<number>>();
  for (const { sets, horn, channel, spring, instance, node } of scene.built.turns) {
    const param = sets ?? (horn ? -1 : channel);
    turned.add(param);
    if (spring === true) springs.set(`${instance} ${node}`, (springs.get(`${instance} ${node}`) ?? new Set()).add(param));
  }
  const sticks = [...springs.values()].filter(({ size }) => size === 2).map((pair) => [...pair]);
  const tilt = Tilt.of(scene);
  const settings = (scene.params ?? []).map((param, channel): Setting => ({ control: paramControl(param), from: "params", channel }));
  for (const [channel, param] of (scene.params ?? []).entries()) {
    const setting = settings[channel] as Setting;
    const { control } = setting;
    const stick = sticks.find((pair) => pair.includes(channel));
    if (tilt?.has(param) === true || (stick !== undefined && stick[0] !== channel)) continue;
    if (stick !== undefined) {
      const rest = ((control.min ?? control.above ?? 0) + (control.max ?? control.below ?? 1)) / 2;
      knobs.push({ ref: holder(holder(param.ref)), name: "Stick", settings: stick.map((each) => ({ ...(settings[each] as Setting), rest })) });
    } else if (turned.has(channel)) knobs.push({ ref: holder(param.ref), name: "Knob", settings: [setting] });
    else values.push({ ref: param.ref, name: capital(control.name), settings: [setting] });
  }
  const keys = new Map<Ref, Ref[]>();
  for (const key of holdsOf(scene)) keys.set(holder(key), [...(keys.get(holder(key)) ?? []), key]);
  const buttons = [...keys].map(([ref, keys]): Input => ({ ref, name: keys.length > 1 ? "Keys" : "Button", keys }));
  const all = [...values, ...knobs, ...buttons, ...(tilt === null ? [] : [{ ref: "@lean" as Ref, name: "Lean", tilt }]), ...air];
  return all.map((each) => {
    if (all.filter(({ name }) => name === each.name).length === 1) return each;
    // A part with two values, such as warmth and damp, says which one as well.
    const part = values.includes(each) ? holder(each.ref) : each.ref;
    const several = values.filter(({ ref }) => holder(ref) === part).length > 1;
    return { ...each, name: `${part.slice(1)}${several ? ` ${each.name.toLowerCase()}` : ""}` };
  });
}

/** What a line asks for, sent as it moves: the newest value, one round of `set`s at a time. It shows
 * that until the session's frames do. `put` says true to be asked again for the same. */
function useLive<T>(shown: T, put: (value: T) => Promise<unknown>): readonly [T, (value: T) => void] {
  const [wanted, setWanted] = useState<{ readonly value: T } | null>(null);
  const work = useRef<{ next: { readonly value: T } | null; busy: boolean; timer: number }>({ next: null, busy: false, timer: 0 });
  const latest = useRef(put);
  latest.current = put;
  useEffect(() => () => window.clearTimeout(work.current.timer), []);
  const want = async (next: { readonly value: T }) => {
    const { current } = work;
    window.clearTimeout(current.timer);
    setWanted(next);
    current.next = next;
    if (current.busy) return;
    current.busy = true;
    while (current.next !== null) {
      const now: { readonly value: T } = current.next;
      current.next = null;
      const [again] = await Promise.all([latest.current(now.value), new Promise((done) => window.setTimeout(done, SET_MS))]);
      if (again === true) current.next ??= now;
    }
    current.busy = false;
    current.timer = window.setTimeout(() => setWanted(null), 200);
  };
  return [wanted === null ? shown : wanted.value, (value) => void want({ value })];
}

/** A slider and its value. With `way` it goes to both sides of a middle, so nothing fills up. */
function Slide({ id, label, frame, off, stops, value, say, put, done, way }: {
  id: string;
  label: string;
  /** What the session has, which a slider that moves is ahead of. */
  frame: number;
  off: boolean;
  stops: readonly number[];
  value: number;
  say: (value: number) => string;
  put: (value: number) => void;
  /** A hand let go. */
  done?: (() => void) | undefined;
  way?: "x" | "y" | undefined;
}) {
  const Way = way === "x" ? MoveHorizontal : MoveVertical;
  // The value keeps the width of its longest, so the slider never moves under a finger.
  const widest = [value, ...[0, 1, -2, -1].map((k) => stops.at(k) as number)].map(say).reduce((most, each) => (each.length > most.length ? each : most));
  return (
    <>
      <span className="flex items-center gap-2.5">
        {way === undefined ? null : <Way aria-hidden="true" className="size-4 shrink-0 text-orbe-muted" />}
        <Slider
          className="min-w-0 flex-1"
          disabled={off}
          format={() => say(value)}
          max={stops.length - 1}
          min={0}
          onValueChange={(at) => put(stops[at] as number)}
          onValueCommit={done}
          thumbAlignment="edge"
          value={nearest(stops, value)}
        >
          <SliderControl className="flex h-9 w-full cursor-pointer touch-none items-center data-[disabled]:opacity-40 pointer-coarse:h-11">
            <SliderTrack className="relative h-1.5 w-full rounded-full bg-orbe-lift">
              {way === undefined ? <SliderIndicator className="absolute h-full rounded-full bg-orbe-accent" /> : <span className="absolute left-1/2 h-full w-0.5 -translate-x-1/2 bg-orbe-muted" />}
              <SliderThumb
                aria-label={label}
                className="block size-5 rounded-full border-[5px] border-orbe-accent bg-white shadow-md has-[:focus-visible]:ring-3 has-[:focus-visible]:ring-orbe-fg pointer-coarse:size-6"
              />
            </SliderTrack>
          </SliderControl>
        </Slider>
      </span>
      <Value frame={frame} id={id} widest={widest}>
        {say(value)}
      </Value>
    </>
  );
}

function Value({ id, frame, children, widest }: { id: string; frame: number; children: string; widest: string }) {
  return (
    <span className="whitespace-nowrap text-right font-medium text-orbe-muted">
      <span aria-hidden="true" className="invisible block h-0">
        {widest}
      </span>
      <span data-frame={frame} data-testid={`${id}-value`}>
        <Figures>{children}</Figures>
      </span>
    </span>
  );
}

const ROUND = "grid h-9 min-w-11 touch-none place-items-center rounded-full px-4 font-semibold enabled:hover:brightness-110 disabled:opacity-40";
const UP = "bg-orbe-lift enabled:active:bg-orbe-accent enabled:active:text-black";

function SettingRow({ label, setting: { control, from, channel, rest }, way, frame, off, send }: { label: string; setting: Setting; way: "x" | "y" | undefined; frame: FrameMessage | null; off: boolean; send: Send }) {
  const { id } = control;
  const shown = frame?.[from]?.[channel] ?? control.start;
  const [value, want] = useLive(shown, (next) => {
    const command = control.command(next);
    // A page that goes away with a stick held over lets it spring back.
    return send(rest === undefined || next === rest ? command : ({ ...command, rest } as Command));
  });
  const say = (at: number) => sayValue(control, at);
  const step = (direction: -1 | 1) => () => want(stepValue(control, value, direction) ?? value);
  const less = useRepeat(step(-1), undefined, 90);
  const more = useRepeat(step(1), undefined, 90);
  if (control.kind === "slider") return <Slide frame={shown} id={id} done={rest === undefined ? undefined : () => want(rest)} label={label} off={off} put={want} say={say} stops={control.stops} value={value} way={way} />;
  return (
    <>
      <span className="flex min-h-9 items-center gap-2 pointer-coarse:min-h-11">
        {control.kind === "toggle" ? (
          <Switch
            aria-label={label}
            checked={value !== 0}
            className="flex h-8 w-13 shrink-0 cursor-pointer items-center rounded-full bg-orbe-lift p-0.75 transition-colors motion-reduce:transition-none data-[checked]:bg-orbe-accent data-[disabled]:opacity-40"
            disabled={off}
            onCheckedChange={(on) => want(on ? 1 : 0)}
          >
            <SwitchThumb className="block size-6.5 rounded-full bg-white shadow-sm transition-transform motion-reduce:transition-none data-[checked]:translate-x-5" />
          </Switch>
        ) : (
          <>
            <button aria-label={`Less ${label}`} className={`${ROUND} ${UP}`} disabled={off || stepValue(control, value, -1) === undefined} type="button" {...less}>
              <Minus aria-hidden="true" className="size-4" />
            </button>
            <button aria-label={`More ${label}`} className={`${ROUND} ${UP}`} disabled={off || stepValue(control, value, 1) === undefined} type="button" {...more}>
              <Plus aria-hidden="true" className="size-4" />
            </button>
          </>
        )}
      </span>
      <Value frame={shown} id={id} widest="-000">
        {say(value)}
      </Value>
    </>
  );
}

const LEANS = Array.from({ length: MOST + 1 }, (_, k) => 2 * k - MOST);
const sayLean = (value: number, more: string, less: string) => (Math.abs(value) < 0.5 ? "0°" : `${Math.round(Math.abs(value))}° ${value > 0 ? more : less}`);

/** What the key `ref` says on itself: its printed label when given, else its name without what all of them start with. */
function keyText(ref: Ref, keys: readonly Ref[], labels: ReadonlyMap<Ref, string>): string {
  const printed = labels.get(ref);
  if (printed !== undefined) return printed;
  let shared = 0;
  while (keys.every((key) => key[shared] === ref[shared])) shared += 1;
  const own = ref.slice(shared);
  return { star: "*", hash: "#" }[own] ?? (keys.every((key) => key.length > shared && key.length <= shared + 4) ? own.toUpperCase() : ref.slice(ref.lastIndexOf(".") + 1));
}

/** How many columns a multi-key grid has (3 for a 3x7 remote, 4 for a 4x4 keypad), inferred from the top row of keys. */
function keyCols(keys: readonly Ref[], scene: SceneMessage): 3 | 4 {
  const byPath = new Map(scene.built.instances.map((each) => [`@${each.path}` as Ref, each]));
  const first = byPath.get(keys[0] as Ref);
  if (first === undefined) return 4;
  const y0 = first.matrix[13] ?? 0;
  let row = 0;
  for (const key of keys) {
    const inst = byPath.get(key);
    if (inst !== undefined && Math.abs((inst.matrix[13] ?? 0) - y0) <= 2) row += 1;
  }
  return row === 3 ? 3 : 4;
}

/** Buttons to hold, each by its own finger, which share the line evenly. One that is down shows it,
 * whoever pressed it. */
function Keys({ name, keys, cols, labels, down, send }: { name: string; keys: readonly Ref[]; cols: 3 | 4; labels: ReadonlyMap<Ref, string>; down: (key: Ref) => boolean; send: Send }) {
  const dense = keys.length > 16;
  const grid = keys.length > 6 ? (cols === 3 ? "grid-cols-3" : "grid-cols-4") : "auto-cols-fr grid-flow-col";
  return (
    <span className={`col-span-3 mr-2.5 grid min-h-9 items-center pointer-coarse:min-h-11 ${dense ? "gap-0.5 py-0" : "gap-1.5 py-0.5"} ${grid}`}>
      {keys.map((ref) => (
        <HoldButton
          className={`grid min-w-0 place-items-center rounded-full px-2 font-semibold enabled:hover:brightness-110 ${dense ? "h-8 text-sm" : "h-9"} ${down(ref) ? "bg-orbe-accent text-black" : UP}`}
          key={ref}
          label={keys.length > 1 ? `Press ${ref.slice(1)}` : `Hold to press ${name}`}
          scope={ref}
          target={{ press: () => void send({ cmd: "press", ref }), release: () => void send({ cmd: "release", ref }) }}
        >
          {keys.length > 1 ? (
            <span className="max-w-full truncate">{keyText(ref, keys, labels)}</span>
          ) : (
            <span className="flex items-center gap-2">
              <Hand aria-hidden="true" className="size-4 shrink-0" />
              Hold to press
            </span>
          )}
        </HoldButton>
      ))}
    </span>
  );
}

/** Puts what a line changed back as the scene starts it, both ways of a stick or a lean at once. */
function Reset({ name, act }: { name: string; act: () => void }) {
  const press = (event: MouseEvent<HTMLButtonElement>) => {
    act();
    // It goes with its press, so a keyboard goes on in the same line.
    if (event.detail === 0) event.currentTarget.closest("[data-testid=input]")?.querySelector<HTMLElement>("input, [role=switch], button")?.focus();
  };
  return (
    <button aria-label={`Reset ${name}`} className="grid size-9 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg pointer-coarse:h-11" data-testid="input-reset" onClick={press} title="Reset" type="button">
      <RotateCcw aria-hidden="true" className="size-4" />
    </button>
  );
}

/** The list, off once the session stopped or faulted, since the session then refuses every `set`. */
export function Inputs({ scene, inputs, source, now, send, onClose }: { scene: SceneMessage; inputs: readonly Input[]; source: SessionSource; /** The newest frame, which the list draws ten times a second. */ now: RefObject<FrameMessage | null>; send: Send; onClose: () => void }) {
  const frame = useLatest(source);
  const off = frame?.state === "stopped" || frame?.state === "faulted";
  const tilt = inputs.find((input) => input.tilt !== undefined)?.tilt;
  const felt = tilt?.lean(frame?.params) ?? FLAT;
  const [lean, want] = useLive<Lean>(felt, (to) => (now.current === null ? Promise.resolve(false) : (tilt as Tilt).step(to, now.current, send)));
  /** What puts a line back, or undefined for one that is as the scene starts it. */
  const reset = ({ settings = [], tilt }: Input): (() => void) | undefined => {
    if (tilt !== undefined) return lean.side === 0 && lean.front === 0 ? undefined : () => want(FLAT);
    const moved = settings.filter(({ control, from, channel }) => (frame?.[from]?.[channel] ?? control.start) !== control.start);
    return moved.length === 0 ? undefined : () => moved.forEach(({ control }) => void send(control.command(control.start)));
  };
  const list = useRef<HTMLDivElement>(null);
  const end = useRef<HTMLSpanElement>(null);
  /** The list goes on below what shows. */
  const [more, setMore] = useState(false);
  useEffect(() => {
    const seen = new IntersectionObserver(([entry]) => setMore(entry?.isIntersecting === false), { root: list.current?.parentElement });
    seen.observe(end.current as HTMLElement);
    return () => seen.disconnect();
  }, []);
  const { switches } = scene.channels;
  const labels = new Map<Ref, string>();
  for (const inst of scene.built.instances) {
    if (inst.label !== undefined) labels.set(`@${inst.path}` as Ref, inst.label);
  }
  return (
    <div
      className="relative grid grid-cols-[fit-content(7.5rem)_minmax(4.5rem,1fr)_max-content_2.25rem] gap-x-2.5 pb-1.5 pl-3.5 pr-1 text-[0.9375rem] leading-tight"
      data-testid="inputs"
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.stopPropagation();
        onClose();
      }}
      // A slider takes only the first finger on the page, and here each finger has its own thing to move.
      onPointerDownCapture={({ nativeEvent }) => void Object.defineProperty(nativeEvent, "isPrimary", { value: true })}
      ref={list}
    >
      {inputs.filter(({ keys }) => !off || keys === undefined).map((input) => {
        const { ref, name, settings = [], keys, tilt } = input;
        const back = off ? undefined : reset(input);
        const rows = tilt === undefined ? Math.max(1, settings.length) : 2;
        return (
          <div className="col-span-4 grid grid-cols-subgrid items-center" data-testid="input" key={`${name} ${ref}`} style={{ gridTemplateRows: `repeat(${rows}, auto)` }}>
            <span className="min-w-0 py-1 font-semibold wrap-anywhere" style={{ gridRow: `span ${rows}` }}>
              {name}
            </span>
            {settings.map((setting, k) => {
              const way = settings.length === 1 ? undefined : k === 0 ? "x" : "y";
              return <SettingRow frame={frame} key={setting.control.id} label={way === undefined ? name : `${name} ${way}`} off={off} send={send} setting={setting} way={way} />;
            })}
            {keys === undefined ? null : <Keys cols={keyCols(keys, scene)} down={(key) => frame?.switches[switches.indexOf(key)] === 1} keys={keys} labels={labels} name={name} send={send} />}
            {tilt === undefined ? null : (
              <>
                <Slide frame={felt.side} id="lean-side" label={`${name} to the side`} off={off} put={(side) => want(leanTo(side, lean.front))} say={(at) => sayLean(at, "right", "left")} stops={LEANS} value={lean.side} way="x" />
                <Slide frame={felt.front} id="lean-front" label={`${name} to the front`} off={off} put={(front) => want(leanTo(lean.side, front))} say={(at) => sayLean(at, "front", "back")} stops={LEANS} value={lean.front} way="y" />
              </>
            )}
            {/* Reset's place is there before Reset is. */}
            {keys === undefined ? <span className="col-start-4 row-start-1 row-end-[-1] self-center">{back === undefined ? null : <Reset act={back} name={name} />}</span> : null}
          </div>
        );
      })}
      {off ? (
        <p className="col-span-4 m-0 py-1 text-sm text-orbe-muted" data-testid="inputs-off">
          {`The session ${frame?.state}, so every input stays where it is.`}
        </p>
      ) : null}
      <span className="col-span-4 h-px" ref={end} />
      {more ? (
        <span aria-hidden="true" className="pointer-events-none sticky bottom-0 col-span-4 -ml-3.5 -mr-1 -mt-7 grid h-7 place-items-end justify-center bg-linear-to-t from-orbe-panel from-35% to-transparent" data-testid="inputs-more">
          <ChevronDown className="size-4" />
        </span>
      ) : null}
    </div>
  );
}
