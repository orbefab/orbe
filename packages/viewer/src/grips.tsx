// What a hand can work, as controls beside the board: each button, each knob, the tilt of the build
// and the block on the bench. The bar shows the one touched last, and the Try tray shows them all.

import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack } from "@ui-sdk/react/slider";
import { ChevronLeft, ChevronRight, Hand, Lock, LockOpen } from "lucide-react";
import { type KeyboardEvent, type PointerEvent as ReactPointerEvent, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { DialPacer, shownParam } from "./dial";
import { Figures } from "./figures";
import { HoldButton } from "./hold-button";
import { useLatest } from "./hooks";
import type { Command, LiveParam, Ref, Reply, SceneMessage } from "./protocol";
import { caught, FLAT, type Lean, leanAngle, MOST, type Room } from "./room";
import { leanWords, useRoom } from "./room-view";
import type { SessionSource } from "./session";
import { stepOf } from "./world";

type Send = (command: Command) => Promise<Reply | null>;

/** One thing a hand can work. */
export type Grip =
  | { readonly kind: "lean"; readonly ref: Ref; readonly name: string }
  | { readonly kind: "block"; readonly ref: Ref; readonly name: string }
  | { readonly kind: "knob"; readonly ref: Ref; readonly name: string; readonly param: LiveParam; readonly channel: number }
  | { readonly kind: "button"; readonly ref: Ref; readonly name: string };

/** Everything to work in `scene`: what has a place in the room first, then the knobs and the buttons
 * in `holds`, in the order the bar steps through them. */
export function gripsOf(scene: SceneMessage, room: Room, holds: readonly Ref[]): readonly Grip[] {
  const grips: Grip[] = [];
  if (room.tilts !== null) grips.push({ kind: "lean", ref: room.tilts, name: "Tilt" });
  if (room.hears !== null) grips.push({ kind: "block", ref: room.hears.ref, name: "Block" });
  for (const [channel, param] of (scene.params ?? []).entries()) {
    const at = param.ref.lastIndexOf(".");
    if (param.ref.slice(at + 1) !== "position") continue;
    const ref = param.ref.slice(0, at) as Ref;
    grips.push({ kind: "knob", ref, name: ref.slice(1), param, channel });
  }
  for (const ref of holds) grips.push({ kind: "button", ref, name: ref.slice(1) });
  return grips;
}

const FACE = "touch-none select-none rounded-full border border-orbe-line bg-orbe-ground";

/** A round level: the dot lies where a marble would roll. A drag on it leans the build as a drag on
 * the board does, and the arrow keys lean it five degrees and leave it there. */
function LeanPad({ room, px }: { room: Room; px: number }) {
  const { lean } = useRoom(room);
  const drag = useRef<{ id: number; x: number; y: number; from: Lean } | null>(null);
  const middle = px / 2;
  const reach = middle - 9;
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
      aria-label={`Tilt the board. ${leanWords(lean)}. The arrow keys lean it, and Home lays it flat`}
      className={`${FACE} relative shrink-0 cursor-grab active:cursor-grabbing`}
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
        const per = MOST / Math.max(reach, 80);
        room.lean(caught(now.from.side + (event.clientX - now.x) * per, now.from.front + (event.clientY - now.y) * per, now.from.turn));
      }}
      onPointerUp={end}
      style={{ width: px, height: px }}
      type="button"
    >
      <svg aria-hidden="true" className="absolute inset-0" height={px} viewBox={`0 0 ${px} ${px}`} width={px}>
        <g className="stroke-orbe-line" fill="none" strokeWidth={1}>
          <path d={`M${middle} 5V${px - 5}M5 ${middle}H${px - 5}`} />
          {px > 70 ? <circle cx={middle} cy={middle} r={reach / 2} /> : null}
          <circle cx={middle} cy={middle} r={px > 70 ? 11 : 8} />
        </g>
        <circle className="fill-orbe-accent" cx={x} cy={y} r={px > 70 ? 8 : 6} />
      </svg>
    </button>
  );
}

const SMALL = "flex min-h-9 shrink-0 items-center gap-1.5 rounded-full bg-orbe-field px-3 text-sm font-semibold hover:bg-orbe-lift aria-pressed:bg-orbe-lift";

function KeepButton({ room }: { room: Room }) {
  const { kept, lean } = useRoom(room);
  const flat = leanAngle(lean) === 0 && lean.turn === 0;
  return (
    <button
      aria-pressed={kept}
      className={SMALL}
      data-testid="lean-keep"
      onClick={() => room.keep(!kept)}
      title={kept ? "Lay the board flat on the bench" : "The board stays leaned when you let go"}
      type="button"
    >
      {kept ? <Lock aria-hidden="true" className="size-3.5" /> : <LockOpen aria-hidden="true" className="size-3.5 text-orbe-muted" />}
      {kept && !flat ? "Put down" : kept ? "Stays" : "Stay"}
    </button>
  );
}

/** A whole number a person types, sent on Enter or when the field is left. */
function Degrees({ label, value, most, put }: { label: string; value: number; most: number; put: (value: number) => void }) {
  const [typed, setTyped] = useState<string | null>(null);
  const commit = () => {
    const next = typed === null || typed.trim() === "" ? Number.NaN : Number(typed);
    setTyped(null);
    if (Number.isFinite(next)) put(Math.max(-most, Math.min(most, next)));
  };
  return (
    <label className="flex items-center gap-1.5 text-xs font-semibold text-orbe-muted">
      <span className="w-9">{label}</span>
      <input
        className="h-8 w-14 rounded-full bg-orbe-field text-center text-sm font-semibold text-orbe-fg outline-none focus:ring-2 focus:ring-orbe-accent"
        data-testid={`lean-${label.toLowerCase()}`}
        inputMode="numeric"
        onBlur={commit}
        onChange={(event) => setTyped(event.currentTarget.value)}
        onFocus={(event) => event.currentTarget.select()}
        onKeyDown={(event) => {
          if (event.key === "Enter") commit();
          else if (event.key === "Escape") setTyped(null);
        }}
        value={typed ?? String(Math.round(value))}
      />
    </label>
  );
}

/** Exact degrees for how the build is held. It stays there, as no hand holds it. */
export function LeanNumbers({ room }: { room: Room }) {
  const { lean } = useRoom(room);
  const put = (part: Partial<Lean>) => {
    const next = { ...lean, ...part };
    const over = leanAngle(next) / MOST;
    room.hold(over > 1 ? { ...next, side: next.side / over, front: next.front / over } : next);
  };
  return (
    <div className="grid gap-1">
      <Degrees label="Right" most={90} put={(side) => put({ side })} value={lean.side} />
      <Degrees label="Front" most={90} put={(front) => put({ front })} value={lean.front} />
      <Degrees label="Turn" most={180} put={(turn) => put({ turn })} value={lean.turn} />
    </div>
  );
}

/** What the tilt sensor feels: g on each axis, and the turn while it turns. */
export function Felt({ room }: { room: Room }) {
  const { accel, gyro } = useRoom(room);
  const row = (name: string, values: readonly number[], digits: number, unit: string) => (
    <div className="flex items-baseline gap-2 whitespace-nowrap">
      <span className="w-9 text-orbe-muted">{name}</span>
      {values.map((value, k) => (
        <span className="w-10 text-right font-semibold" key={k}>
          <Figures>{value.toFixed(digits).replace(/^-(0(?:\.0*)?)$/, "$1")}</Figures>
        </span>
      ))}
      <span className="text-orbe-muted">{unit}</span>
    </div>
  );
  return (
    <div className="grid gap-0.5 text-xs" data-testid="felt">
      {row("Pull", accel, 2, "g")}
      {row("Turn", gyro, 0, "°/s")}
    </div>
  );
}

const TRACK = "relative h-1.5 w-full rounded-full bg-orbe-lift";

function Slide({ label, value, min, max, step, text, onChange, onEnd }: { label: string; value: number; min: number; max: number; step: number; text: string; onChange: (value: number) => void; onEnd?: () => void }) {
  return (
    <div className="min-w-0 flex-1">
    <Slider format={() => text} max={max} min={min} onValueChange={onChange} onValueCommit={() => onEnd?.()} step={step} thumbAlignment="edge" value={Math.max(min, Math.min(max, value))}>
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

function KnobSlide({ grip, source, send }: { grip: Extract<Grip, { kind: "knob" }>; source: SessionSource; send: Send }) {
  const { param, channel, name } = grip;
  const [value, move] = useKnob(param, channel, source, send);
  const step = stepOf(param);
  const [low, high] = [param.min ?? (param.above ?? 0) + step, param.max ?? (param.below ?? 1) - step];
  const share = `${Math.round(((value - low) / (high - low)) * 100)}%`;
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2.5">
      <Slide label={`Turn ${name}`} max={high} min={low} onChange={move} step={step} text={shownParam(param, value)} value={value} />
      <span className="w-10 shrink-0 text-right text-sm font-semibold">
        <Figures>{share}</Figures>
      </span>
    </div>
  );
}

/** How far the block stands, in cm. */
function BlockSlide({ room }: { room: Room }) {
  const { distance, placed } = useRoom(room);
  const cm = distance === null ? 30 : distance / 10;
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2.5">
      <Slide label="How far the block is, in cm" max={30} min={2} onChange={(value) => room.setDistance(value * 10)} step={0.5} text={`${cm.toFixed(1)} cm`} value={cm} />
      <span className="w-16 shrink-0 whitespace-nowrap text-right text-sm font-semibold">
        <Figures>{distance === null ? (placed ? "nothing" : "aside") : `${cm.toFixed(1)} cm`}</Figures>
      </span>
    </div>
  );
}

const HOLD = "flex items-center justify-center gap-1.5 rounded-full bg-orbe-field text-sm font-semibold hover:bg-orbe-lift active:bg-orbe-accent active:text-black";

function PressGrip({ grip, send, className, words }: { grip: Grip; send: Send; className: string; words: string }) {
  const target = { press: () => void send({ cmd: "press", ref: grip.ref }), release: () => void send({ cmd: "release", ref: grip.ref }) };
  return (
    <HoldButton className={`${HOLD} ${className}`} label={`Hold to press ${grip.name}`} scope={grip.ref} target={target}>
      <Hand aria-hidden="true" className="size-4 shrink-0" />
      <span className="truncate">{words}</span>
    </HoldButton>
  );
}

const STEP = "grid h-9 w-7 shrink-0 place-items-center text-orbe-muted hover:text-orbe-fg";

/** The control a hand touched last, large enough to use, with ‹ › to reach the others. While a hand
 * holds it, it stays, whatever is touched on the board. */
export function FollowGrip({ grips, at, choose, room, source, send, phone }: { grips: readonly Grip[]; at: Ref | null; choose: (ref: Ref) => void; room: Room; source: SessionSource; send: Send; phone: boolean }) {
  const [held, setHeld] = useState<Ref | null>(null);
  const { lean } = useRoom(room);
  useEffect(() => {
    if (held === null) return;
    const free = () => setHeld(null);
    window.addEventListener("pointerup", free);
    window.addEventListener("pointercancel", free);
    window.addEventListener("blur", free);
    return () => {
      window.removeEventListener("pointerup", free);
      window.removeEventListener("pointercancel", free);
      window.removeEventListener("blur", free);
    };
  }, [held]);
  const wanted = held ?? at;
  const grip = grips.find(({ ref }) => ref === wanted) ?? grips[0];
  if (grip === undefined) return null;
  const step = (by: number) => choose((grips[(grips.indexOf(grip) + by + grips.length) % grips.length] as Grip).ref);
  const many = grips.length > 1;
  return (
    <div aria-label="Controls" className={`flex min-w-0 items-center gap-0.5 rounded-full bg-orbe-field ${phone ? "order-first w-full" : "w-[21rem] max-w-full"}`} data-grip={grip.ref} data-testid="follow" role="group">
      {many ? (
        <button aria-label="Previous control" className={STEP} data-testid="hold-previous" onClick={() => step(-1)} title="Previous control" type="button">
          <ChevronLeft aria-hidden="true" className="size-4" />
        </button>
      ) : (
        <span className="w-2" />
      )}
      <div className="flex min-h-11 min-w-0 flex-1 items-center gap-2" onPointerDownCapture={() => setHeld(grip.ref)}>
        {grip.kind === "button" ? (
          <PressGrip className="min-h-9 flex-1 px-3" grip={grip} send={send} words={`Hold to press ${grip.name}`} />
        ) : grip.kind === "lean" ? (
          <>
            <LeanPad px={40} room={room} />
            <span className="min-w-0 flex-1 truncate text-sm font-semibold" data-testid="lean-words">
              <Figures>{leanAngle(lean) === 0 ? "Tilt the board" : leanWords(lean)}</Figures>
            </span>
            <KeepButton room={room} />
          </>
        ) : (
          <>
            <span className="max-w-20 shrink-0 truncate text-sm font-semibold">{grip.name}</span>
            {grip.kind === "knob" ? <KnobSlide grip={grip} key={grip.ref} send={send} source={source} /> : <BlockSlide room={room} />}
          </>
        )}
      </div>
      {many ? (
        <button aria-label="Next control" className={STEP} data-testid="hold-next" onClick={() => step(1)} title="Next control" type="button">
          <ChevronRight aria-hidden="true" className="size-4" />
        </button>
      ) : (
        <span className="w-2" />
      )}
      <span aria-live="polite" className="sr-only">
        {grip.name}
      </span>
    </div>
  );
}

const Tile = ({ name, children, className = "" }: { name: string; children: ReactNode; className?: string }) => (
  <div className={`flex min-w-0 flex-col gap-1 ${className}`}>
    <span className="truncate text-xs font-semibold text-orbe-muted">{name}</span>
    {children}
  </div>
);

/** Every control of the build at once, sized for a hand. */
export function TryTray({ grips, room, source, send, phone }: { grips: readonly Grip[]; room: Room; source: SessionSource; send: Send; phone: boolean }) {
  const { lean } = useRoom(room);
  const buttons = grips.filter((grip) => grip.kind === "button");
  const slides = grips.filter((grip) => grip.kind === "knob" || grip.kind === "block");
  const leans = grips.some((grip) => grip.kind === "lean");
  return (
    <div className={`flex gap-x-6 gap-y-2.5 px-2 pb-1 pt-1.5 ${phone ? "w-full flex-col" : "w-full items-center justify-between"}`} data-testid="tray">
      {leans ? (
        <div className={`flex items-center gap-3.5 ${phone ? "justify-between" : ""}`}>
          <LeanPad px={phone ? 112 : 92} room={room} />
          <div className="grid w-56 gap-1.5">
            <span className="text-sm font-semibold" data-testid="lean-words">
              <Figures>{leanAngle(lean) === 0 ? (phone ? "Drag the board or the dot" : "Drag the board to tilt it") : leanWords(lean)}</Figures>
            </span>
            <Felt room={room} />
            <div className="flex">
              <KeepButton room={room} />
            </div>
          </div>
          {phone ? null : <LeanNumbers room={room} />}
        </div>
      ) : null}
      {slides.length === 0 ? null : (
        <div className={`grid min-w-0 flex-1 gap-x-5 gap-y-1 ${phone ? "" : "min-w-56"}`}>
          {slides.map((grip) => (
            <Tile key={grip.ref} name={grip.kind === "block" ? "Block, in front of the sensor" : grip.name}>
              {grip.kind === "knob" ? <KnobSlide grip={grip} send={send} source={source} /> : <BlockSlide room={room} />}
            </Tile>
          ))}
        </div>
      )}
      {buttons.length === 0 ? null : (
        <div className={`flex flex-wrap gap-2 ${phone ? "" : "max-w-72"}`}>
          {buttons.map((grip) => (
            <PressGrip className={phone ? "min-h-14 min-w-24 flex-1 px-4" : "min-h-14 min-w-28 px-4"} grip={grip} key={grip.ref} send={send} words={grip.name} />
          ))}
        </div>
      )}
    </div>
  );
}
