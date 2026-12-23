// The Inputs card: each world quantity and live param as a slider under a typed number between −
// and + buttons, and each bool as a switch. A drag or a held button walks the value and sends one
// `set` when it lifts. Enter, Tab or leaving the field sends the typed text to the session verbatim, as
// `orbe set` reads it, so nothing snaps to a grid on the page. Escape drops it.

import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack } from "@ui-sdk/react/slider";
import { Switch, SwitchThumb } from "@ui-sdk/react/switch";
import { Minus, Plus } from "lucide-react";
import { type KeyboardEvent as ReactKeyboardEvent, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Chevron } from "./cards";
import { useLatest, useRepeat } from "./hooks";
import type { Command, Reply, SceneMessage } from "./protocol";
import type { SessionSource } from "./session";
import {
  type Control,
  formatValue,
  groupParamControls,
  IDLE,
  nearest,
  nextThumb,
  paramControl,
  shownValue,
  stepValue,
  type Thumb,
  type ThumbEvent,
  worldControl,
} from "./world";

type Send = (command: Command, reportRefusal?: boolean) => Promise<Reply | null>;

/** How long the keys wait after the last press before they send, so a burst or a held arrow
 * sends one `set`. */
const SETTLE_MS = 300;

/** A control's shown value: the frame's, or the one the person moved to, sent or had accepted
 * until a frame shows it. */
function useThumb(control: Control, frame: number, send: (command: Command) => Promise<boolean>) {
  const [thumb, setThumb] = useState<Thumb>(IDLE);
  // `began` is what the control showed when the person took the thumb.
  const live = useRef({ thumb, frame, began: frame });
  live.current.frame = frame;
  const apply = useCallback(
    (event: ThumbEvent) => {
      const before = live.current.thumb;
      const after = nextThumb(before, event);
      if (after.kind === "moving" && before.kind !== "moving") live.current.began = shownValue(before, live.current.frame);
      live.current.thumb = after;
      setThumb(after);
      if (after.kind === "sending" && after !== before) {
        const value = after.value;
        void send(control.command(value)).then((ok) => apply({ type: "replied", value, ok, frame: live.current.frame }));
      }
    },
    [control, send],
  );
  useEffect(() => apply({ type: "frame" }), [apply, frame]);
  return { thumb, live, apply };
}

/** The value an ok `set` reply accepted, when it says. */
function acceptedValue(reply: Reply): number | null {
  if (!reply.ok || typeof reply.data !== "object" || reply.data === null || !("value" in reply.data)) return null;
  const value = (reply.data as { value?: unknown }).value;
  if (typeof value === "number") return value;
  if (typeof value === "boolean") return value ? 1 : 0;
  return null;
}

/** Why the session refused typed text: its message and its hint line, as the CLI prints them. */
interface Refusal {
  readonly message: string;
  readonly hint: string;
}

/** Typed text, sent verbatim to the session's `set` once, on Enter or when the field loses focus,
 * and its refusal. Text left empty, or as the field shows the frame's value, sends nothing. */
function useTyped(control: Control, frame: { readonly current: { readonly frame: number } }, apply: (event: ThumbEvent) => void, send: Send) {
  const [typed, setTyped] = useState<string | null>(null);
  const [why, setWhy] = useState<Refusal | null>(null);
  const seq = useRef(0);
  // The text already sent, so leaving the field after Enter, or after a refusal, sends nothing more.
  const sent = useRef<string | null>(null);
  const reset = useCallback(() => {
    seq.current += 1;
    sent.current = null;
    setTyped(null);
    setWhy(null);
  }, []);
  const change = useCallback((value: string) => {
    seq.current += 1;
    sent.current = null;
    setTyped(value);
    setWhy(null);
  }, []);
  const submit = useCallback(
    (shown: string) => {
      if (typed === null || typed.trim() === "" || typed.trim() === shown) {
        reset();
        return;
      }
      if (sent.current === typed) return;
      sent.current = typed;
      const id = ++seq.current;
      setWhy(null);
      void send(control.commandText(typed), false).then((reply) => {
        if (reply === null || seq.current !== id) return;
        if (!reply.ok) {
          setWhy({ message: reply.error.message, hint: reply.error.hint });
          return;
        }
        sent.current = null;
        setTyped(null);
        const accepted = acceptedValue(reply);
        if (accepted !== null) apply({ type: "land", value: accepted, frame: frame.current.frame });
      });
    },
    [apply, control, frame, reset, send, typed],
  );
  return { typed, why, reset, change, submit };
}

const BIG =
  "grid size-10 shrink-0 touch-none select-none place-items-center rounded-full enabled:hover:bg-orbe-lift enabled:active:bg-orbe-accent enabled:active:text-black disabled:opacity-35";

function InputRow({ control, frame, off, send, caption }: { control: Control; frame: number; off: boolean; send: Send; caption?: string }) {
  const set = useCallback((command: Command) => send(command).then((reply) => reply?.ok === true), [send]);
  const { thumb, live, apply } = useThumb(control, frame, set);
  const { typed, why, reset, change, submit } = useTyped(control, live, apply, send);
  const shown = shownValue(thumb, frame);
  // Enter and leaving the field, by Tab or a click elsewhere, send what was typed alike.
  const commit = () => submit(formatValue(shown));
  const { id, label, unit } = control;
  // A slider's buttons walk its stops, a stepper's its step.
  const nextOf = (from: number, direction: -1 | 1): number | undefined => {
    if (control.kind !== "slider") return stepValue(control, from, direction);
    return control.stops[nearest(control.stops, from) + direction];
  };
  const walk = (direction: -1 | 1) => () => {
    const next = nextOf(shownValue(live.current.thumb, live.current.frame), direction);
    if (next === undefined) return;
    reset();
    apply({ type: "move", value: next });
  };
  const settle = () => apply({ type: "settle", frame: live.current.frame });
  const less = useRepeat(walk(-1), settle, 90);
  const more = useRepeat(walk(1), settle, 90);
  // Keys walk the value as the buttons do, and a burst of them, or a held key, sends one `set`
  // once they stop for SETTLE_MS.
  const keyTimer = useRef(0);
  useEffect(() => () => window.clearTimeout(keyTimer.current), []);
  const key = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    const from = shownValue(live.current.thumb, live.current.frame);
    let to: number | undefined;
    // Up to `count` steps, stopping at the end of the range.
    const steps = (count: number, direction: -1 | 1) => {
      let at = from;
      for (let k = 0; k < count; k += 1) {
        const next = nextOf(at, direction);
        if (next === undefined) break;
        at = next;
      }
      return at;
    };
    if (event.key === "ArrowUp") to = steps(1, 1);
    else if (event.key === "ArrowDown") to = steps(1, -1);
    else if (event.key === "PageUp") to = steps(10, 1);
    else if (event.key === "PageDown") to = steps(10, -1);
    else if (event.key === "Home" && control.kind === "slider") to = control.stops[0];
    else if (event.key === "End" && control.kind === "slider") to = control.stops.at(-1);
    else return;
    event.preventDefault();
    if (to === undefined || to === from) return;
    reset();
    apply({ type: "move", value: to });
    window.clearTimeout(keyTimer.current);
    keyTimer.current = window.setTimeout(settle, SETTLE_MS);
  };
  const name = caption ?? label;
  const named = unit === "" ? label : `${label} in ${unit}`;
  if (control.kind === "toggle") {
    const on = shown !== 0;
    return (
      <div className="flex items-center gap-2 py-1">
        <span className="min-w-0 flex-1 break-words text-sm font-semibold">{name}</span>
        <span className="sr-only" data-frame={String(frame)} data-testid={`${id}-value`}>
          {on ? "true" : "false"}
        </span>
        <Switch
          aria-label={label}
          checked={on}
          className="flex h-8 w-13 shrink-0 cursor-pointer items-center rounded-full bg-orbe-lift p-0.75 transition-colors motion-reduce:transition-none data-[checked]:bg-orbe-accent data-[disabled]:opacity-40"
          data-testid={id}
          disabled={off}
          onCheckedChange={(next) => apply({ type: "send", value: next ? 1 : 0, frame: live.current.frame })}
        >
          <SwitchThumb className="block size-6.5 rounded-full bg-white shadow-sm transition-transform motion-reduce:transition-none data-[checked]:translate-x-5" />
        </Switch>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-1.5" data-testid={id}>
      <div className="flex flex-col gap-1.5 @xs:flex-row @xs:items-center @xs:justify-between">
        <label className="min-w-0 break-words text-sm font-semibold" htmlFor={`${id}-value`}>
          {name}
          {unit === "" ? "" : ` (${unit})`}
        </label>
        <div className={`flex w-full shrink-0 items-center @xs:w-40 rounded-full bg-orbe-field ring-inset focus-within:ring-2 ${why === null ? "focus-within:ring-orbe-accent" : "ring-2 ring-orbe-bad"}`}>
          <button aria-label={`Less ${label}`} className={BIG} data-testid={`${id}-dec`} disabled={off || nextOf(shown, -1) === undefined} type="button" {...less}>
            <Minus aria-hidden="true" className="size-4" />
          </button>
          <input
            aria-label={named}
            className="h-10 min-w-0 flex-1 bg-transparent px-2 text-center text-base font-semibold text-orbe-fg outline-none"
            data-frame={String(frame)}
            data-testid={`${id}-value`}
            disabled={off}
            id={`${id}-value`}
            inputMode="decimal"
            onBlur={commit}
            onChange={(event) => change(event.currentTarget.value)}
            onFocus={(event) => event.currentTarget.select()}
            onKeyDown={(event) => {
              if (event.key === "Escape") reset();
              else if (event.key === "Enter") commit();
              else key(event);
            }}
            value={typed ?? formatValue(shown)}
          />
          <button aria-label={`More ${label}`} className={BIG} data-testid={`${id}-inc`} disabled={off || nextOf(shown, 1) === undefined} type="button" {...more}>
            <Plus aria-hidden="true" className="size-4" />
          </button>
        </div>
      </div>
      {control.kind === "slider" ? (
        <Slider
          disabled={off}
          format={() => (unit === "" ? formatValue(shown) : `${formatValue(shown)} ${unit}`)}
          max={control.stops.length - 1}
          min={0}
          onValueChange={(at) => {
            const value = control.stops[at];
            if (value === undefined) return;
            reset();
            // A drag that ends where it began commits nothing, so the value it began at comes back.
            const { thumb: held, began, frame: latest } = live.current;
            if (held.kind === "moving" && at === nearest(control.stops, began)) apply({ type: "back", value: began, frame: latest });
            else apply({ type: "move", value });
          }}
          onValueCommit={settle}
          thumbAlignment="edge"
          value={nearest(control.stops, shown)}
        >
          <SliderControl className="flex h-7 cursor-pointer touch-none items-center data-[disabled]:opacity-40">
            <SliderTrack className="relative h-1.5 w-full rounded-full bg-orbe-lift">
              <SliderIndicator className="absolute h-full rounded-full bg-orbe-accent" />
              <SliderThumb
                aria-label={named}
                className="block size-5 rounded-full border-[5px] border-orbe-accent bg-white shadow-md has-[:focus-visible]:ring-3 has-[:focus-visible]:ring-orbe-fg"
                data-testid={`${id}-slider`}
              />
            </SliderTrack>
          </SliderControl>
        </Slider>
      ) : null}
      {why === null ? null : (
        <div className="px-1 text-xs leading-snug">
          <div className="text-orbe-bad" data-testid={`${id}-error`}>
            {why.message}
          </div>
          {why.hint === "" ? null : (
            <div className="text-orbe-muted" data-testid={`${id}-hint`}>
              hint: {why.hint}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** A part with more than two inputs, such as a 6-axis IMU, folded to its name until opened. */
function InputGroup({ part, children }: { part: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const slug = part.replaceAll(".", "-");
  return (
    <div className="flex flex-col gap-2" data-testid={`param-group-${slug}`}>
      <button
        aria-expanded={open}
        className="flex min-h-9 items-center gap-1.5 text-left text-sm font-semibold"
        data-testid={`param-group-${slug}-toggle`}
        onClick={() => setOpen((was) => !was)}
        type="button"
      >
        <span>{part}</span>
        <Chevron open={open} />
      </button>
      {open ? <div className="flex flex-col gap-3 border-l-2 border-orbe-line pl-3">{children}</div> : null}
    </div>
  );
}

/** Every world quantity, then each part's live params, off once the session stopped or faulted,
 * since the session then refuses every `set`. */
export function InputsBody({ scene, source, send }: { scene: SceneMessage; source: SessionSource; send: Send }) {
  const frame = useLatest(source);
  const world = useMemo(() => (scene.world ?? []).map(worldControl), [scene]);
  const params = useMemo(() => (scene.params ?? []).map(paramControl), [scene]);
  const groups = useMemo(() => groupParamControls(params), [params]);
  const off = frame?.state === "stopped" || frame?.state === "faulted";
  return (
    <div className="@container flex flex-col gap-4 px-3.5 pb-3.5" data-testid="inputs">
      {world.map((control, k) => (
        <InputRow control={control} frame={frame?.world?.[k] ?? control.start} key={control.id} off={off} send={send} />
      ))}
      {groups.map((group) => {
        const rows = group.items.map(({ control, index }) => (
          <InputRow
            caption={group.collapsible ? control.name : undefined}
            control={control}
            frame={frame?.params?.[index] ?? control.start}
            key={control.id}
            off={off}
            send={send}
          />
        ));
        return group.collapsible ? (
          <InputGroup key={group.part} part={group.part}>
            {rows}
          </InputGroup>
        ) : (
          rows
        );
      })}
      {off ? (
        <p className="m-0 text-sm text-orbe-muted" data-testid="inputs-off">
          {`The session ${frame?.state}, so every input stays where it is.`}
        </p>
      ) : null}
    </div>
  );
}
