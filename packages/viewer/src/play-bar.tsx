// What runs the session, and what it says: the project's name, Play, the time, a button that holds
// the scene's own button down, and what a person watching must not miss.

import { Hand, Pause, Play } from "lucide-react";
import { useEffect, useState } from "react";
import { Figures } from "./figures";
import { HoldButton } from "./hold-button";
import type { Command, FrameMessage, FrameState, Ref, SceneMessage } from "./protocol";
import type { SessionSource } from "./session";
import { SpeedMeter } from "./speed";

/** The look every bar, card and note over the view shares. */
export const PANEL = "pointer-events-auto bg-orbe-panel font-orbe text-orbe-fg shadow-orbe";
/** A note over the view. */
const NOTE = `${PANEL} max-w-full rounded-orbe-bar px-3.5 py-2 text-sm`;

/** How many warnings nothing accepted a frame has, with the fault as one more. */
export const openWarnings = (frame: FrameMessage | null): number => (frame?.warning?.count ?? 0) + (frame?.fault === undefined ? 0 : 1);

/** The part Hold to press drives, and whether the button names it. */
export interface Hold {
  readonly ref: Ref;
  readonly named: boolean;
}

/** The part Hold to press drives: the first of the scene's own parts that presses. It is named
 * when the scene has more than one. A click on such a part presses it and never selects it. */
export function holdOf(scene: SceneMessage): Hold | null {
  const own = scene.built.instances.filter((each) => each.pressable && !each.path.includes(".")).map((each): Ref => `@${each.path}`);
  const ref = own[0];
  return ref === undefined ? null : { ref, named: own.length > 1 };
}

/** `t_ps` in seconds, to the microsecond. */
const seconds = (t_ps: number) => `${(t_ps / 1e12).toFixed(6)} s`;

/** The latest frame. Each piece here reads frames itself, so a frame redraws only them. */
function useFrameNow(source: SessionSource): FrameMessage | null {
  const [frame, setFrame] = useState<FrameMessage | null>(null);
  useEffect(
    () =>
      source.subscribe((message) => {
        if (message.type === "frame") setFrame(message);
      }),
    [source],
  );
  return frame;
}

/** The project's name. A Block a page runs itself has none. */
export function Project({ name }: { name: string | undefined }) {
  if (name === undefined) return null;
  return (
    <h1 className="m-0 min-w-0 truncate px-1 font-orbe text-base font-semibold text-orbe-fg [text-shadow:0_0_6px_var(--screen)]" data-testid="project" title={name}>
      {name}
    </h1>
  );
}

/** The time, to the hundredth while it runs and to the microsecond, as the CLI prints it, once it
 * stands still. Under it is how fast it runs, or the state. It keeps one width, so Play never
 * moves under the pointer. A screen reader reads the same from {@link PlayControls}. */
export function Clock({ source }: { source: SessionSource }) {
  const [now, setNow] = useState<{ readonly state: FrameState; readonly t_ps: number; readonly speed: string | null } | null>(null);
  useEffect(() => {
    const meter = new SpeedMeter();
    return source.subscribe((message) => {
      if (message.type === "frame") setNow({ state: message.state, t_ps: message.t_ps, speed: meter.read(message.state, message.t_ps, performance.now()) });
    });
  }, [source]);
  if (now === null) return null;
  return (
    <span aria-hidden="true" className="flex min-w-24 shrink-0 flex-col whitespace-nowrap px-1 font-orbe text-sm leading-tight text-orbe-fg" data-testid="clock">
      <span className="font-semibold">
        <Figures>{now.state === "playing" ? `${(now.t_ps / 1e12).toFixed(2)} s` : seconds(now.t_ps)}</Figures>
      </span>
      <span className="text-xs leading-tight text-orbe-muted" data-testid={now.speed === null ? undefined : "speed"}>
        {now.speed ?? now.state}
      </span>
    </span>
  );
}

/** Play or Pause, the clock where the bar has one, and Hold to press. On a phone each one is an item
 * of the bar's own, so a row takes all that fits. */
export function PlayControls({
  source,
  send,
  hold,
  clock,
  phone,
}: {
  source: SessionSource;
  send: (command: Command) => void;
  /** The part Hold to press drives, or null for no such button. */
  hold: Hold | null;
  clock: boolean;
  phone: boolean;
}) {
  const now = useFrameNow(source);
  if (now === null) return null;
  const playing = now.state === "playing";
  const ended = now.state === "stopped" || now.state === "faulted";
  const name = playing ? "Pause" : "Play";
  return (
    <div className={phone ? "contents" : "flex min-w-0 max-w-full flex-wrap items-center gap-1.5"} data-testid="controls">
      <button
        aria-label={name}
        className="grid size-9 shrink-0 place-items-center rounded-full bg-orbe-fg text-orbe-ground enabled:hover:opacity-85 disabled:opacity-40"
        data-testid="play"
        disabled={ended}
        onClick={() => send({ cmd: playing ? "pause" : "play" })}
        title={name}
        type="button"
      >
        {playing ? <Pause aria-hidden="true" className="size-4 fill-current" /> : <Play aria-hidden="true" className="ml-0.5 size-4 fill-current" />}
      </button>
      <span className="sr-only" data-testid="state">
        {now.state}
      </span>
      <span className="sr-only" data-testid="time">
        t = {seconds(now.t_ps)}
      </span>
      {clock ? <Clock source={source} /> : null}
      {hold === null || ended ? null : (
        <HoldButton
          className="flex min-h-9 min-w-0 items-center gap-1.5 rounded-full bg-orbe-field px-3.5 text-sm font-semibold hover:bg-orbe-lift active:bg-orbe-accent active:text-black"
          key={hold.ref}
          target={{ press: () => send({ cmd: "press", ref: hold.ref }), release: () => send({ cmd: "release", ref: hold.ref }) }}
        >
          <Hand aria-hidden="true" className="size-4 shrink-0" />
          {hold.named ? `Hold to press ${hold.ref.slice(1)}` : "Hold to press"}
        </HoldButton>
      )}
    </div>
  );
}

/** What a press while paused waits for, the newest warning, and the fault once the session
 * faulted. With only the circuit showing, the fault alone stays, so a run that stopped says why. */
export function Notices({
  source,
  waiting,
  onlyFault,
  onWarning,
}: {
  source: SessionSource;
  /** The session's time, in ps, when a part was last pressed while paused, or null. */
  waiting: number | null;
  onlyFault: boolean;
  onWarning: () => void;
}) {
  const now = useFrameNow(source);
  if (now === null) return null;
  return (
    <>
      {!onlyFault && now.state === "paused" && waiting === now.t_ps ? (
        <div className={NOTE} data-testid="paused-press" role="status">
          Paused. Press Play first.
        </div>
      ) : null}
      {onlyFault || now.warning === undefined ? null : (
        <button className={`${NOTE} flex items-start gap-2 text-left hover:bg-orbe-field`} data-testid="newest-warning" onClick={onWarning} title={now.warning.message} type="button">
          <span aria-hidden="true" className="mt-px grid size-[1.125rem] shrink-0 place-items-center rounded-full bg-orbe-warn text-xs font-bold leading-none text-black">
            !
          </span>
          <span className="line-clamp-2 min-w-0 break-words">
            <Figures>{now.warning.message}</Figures>
          </span>
          {now.warning.count > 1 ? <span className="shrink-0 font-semibold text-orbe-warn" data-testid="more-warnings">{`+${now.warning.count - 1}`}</span> : null}
        </button>
      )}
      {now.fault === undefined ? null : (
        <pre className={`${NOTE} m-0 whitespace-pre-wrap font-orbe-mono text-orbe-bad`} data-testid="fault">
          {now.fault}
        </pre>
      )}
    </>
  );
}
