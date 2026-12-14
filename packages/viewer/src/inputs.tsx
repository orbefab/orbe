// The Inputs card: each world quantity and live param as a typed number between large − and +
// buttons, and each bool as one large switch. A held button walks the value and sends one `set`
// when it lifts. Enter, Tab or leaving the field sends the typed text to the session verbatim, as
// `orbe set` reads it, so nothing snaps to a grid on the page. Escape drops it.

import { type KeyboardEvent as ReactKeyboardEvent, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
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
  const live = useRef({ thumb, frame });
  live.current.frame = frame;
  const apply = useCallback(
    (event: ThumbEvent) => {
      const before = live.current.thumb;
      const after = nextThumb(before, event);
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
  "grid h-10 w-10 shrink-0 select-none place-items-center rounded-md border border-orbe-line bg-orbe-field text-[18px] text-orbe-fg [touch-action:none] hover:border-orbe-field-line active:bg-orbe-accent/30 disabled:opacity-40";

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
  if (control.kind === "toggle") {
    const on = shown !== 0;
    return (
      <div className="flex items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-[12px] text-orbe-muted">{name}</span>
        <span className="sr-only" data-frame={String(frame)} data-testid={`${id}-value`}>
          {on ? "true" : "false"}
        </span>
        <button
          aria-checked={on}
          aria-label={label}
          className={`h-10 w-20 rounded-md border text-[13px] disabled:opacity-40 ${on ? "border-orbe-accent/60 bg-orbe-accent/25 text-orbe-accent" : "border-orbe-line bg-orbe-field text-orbe-fg"}`}
          data-testid={id}
          disabled={off}
          onClick={() => apply({ type: "send", value: on ? 0 : 1, frame: live.current.frame })}
          role="switch"
          type="button"
        >
          {on ? "on" : "off"}
        </button>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-1" data-testid={id}>
      <label className="text-[11px] text-orbe-muted" htmlFor={`${id}-value`}>
        {name}
        {unit === "" ? "" : ` (${unit})`}
      </label>
      <div className="flex items-center gap-1.5">
        <button aria-label={`Less ${label}`} className={BIG} data-testid={`${id}-dec`} disabled={off || nextOf(shown, -1) === undefined} type="button" {...less}>
          −
        </button>
        <input
          aria-label={unit === "" ? label : `${label} in ${unit}`}
          className={`h-10 min-w-0 flex-1 rounded-md border bg-orbe-field px-2 text-center text-[15px] tabular-nums text-orbe-fg outline-none focus:border-orbe-accent ${why === null ? "border-orbe-line" : "border-orbe-bad"}`}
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
          +
        </button>
      </div>
      {why === null ? null : (
        <div className="text-[11px] leading-snug">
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
        className="flex items-center gap-1.5 text-left text-[12px] text-orbe-fg hover:text-orbe-accent"
        data-testid={`param-group-${slug}-toggle`}
        onClick={() => setOpen((was) => !was)}
        type="button"
      >
        <span aria-hidden="true">{open ? "▾" : "▸"}</span>
        <span>{part}</span>
      </button>
      {open ? <div className="flex flex-col gap-2 border-l border-orbe-line pl-2">{children}</div> : null}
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
  if (world.length === 0 && params.length === 0) {
    return <p className="m-0 p-2 text-[12px] text-orbe-muted">This scene declares no world quantity and no live param.</p>;
  }
  const off = frame?.state === "stopped" || frame?.state === "faulted";
  return (
    <div className="flex flex-col gap-2.5 p-2" data-testid="inputs">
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
        <p className="m-0 text-[11px] text-orbe-muted" data-testid="inputs-off">
          {`The session ${frame?.state}, so every input stays where it is.`}
        </p>
      ) : null}
    </div>
  );
}
