// The bar at the page's top left: what the project is, the session's state and time, the buttons
// that run it, and below them what a person watching must not miss.

import { useEffect, useState } from "react";
import { BAR } from "./desk-view";
import { HoldButton } from "./hold-button";
import type { Command, FrameMessage, FrameState, OpenWarning, Ref, SceneMessage } from "./protocol";
import type { SessionSource } from "./session";
import { SpeedMeter } from "./speed";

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

/** What {@link PlayBar} shows of a frame. */
interface Now {
  readonly state: FrameState;
  readonly t_ps: number;
  readonly speed: string | null;
  readonly warning?: OpenWarning;
  readonly fault?: string;
}

/** The project's name over the session's state and time, a button that plays or pauses it and,
 * on the page `orbe show` serves, one that holds the scene's button down. Below them come what a
 * press while paused waits for, the newest warning, and the fault once the session faulted. It
 * reads frames itself, so a frame redraws only this bar. */
export function PlayBar({
  source,
  send,
  nodeRef,
  project,
  hold,
  waiting,
  onWarning,
}: {
  source: SessionSource;
  send: (command: Command) => void;
  nodeRef: (node: HTMLElement | null) => void;
  project: string | undefined;
  /** The part Hold to press drives, or null for no such button. */
  hold: Hold | null;
  /** The session's time, in ps, when a part was last pressed while paused, or null. */
  waiting: number | null;
  onWarning: () => void;
}) {
  const [now, setNow] = useState<Now | null>(null);
  useEffect(() => {
    const meter = new SpeedMeter();
    return source.subscribe((message) => {
      if (message.type === "frame") {
        const speed = meter.read(message.state, message.t_ps, performance.now());
        setNow({ state: message.state, t_ps: message.t_ps, speed, warning: message.warning, fault: message.fault });
      }
    });
  }, [source]);
  if (now === null) return null;
  const playing = now.state === "playing";
  const ended = now.state === "stopped" || now.state === "faulted";
  return (
    <div className="pointer-events-none flex min-w-0 flex-col items-start gap-2" ref={nodeRef}>
      {project === undefined ? null : (
        <h1 className="m-0 max-w-full truncate rounded bg-orbe-panel/80 px-1.5 text-[14px] font-semibold leading-6 text-orbe-fg" data-testid="project" title={project}>
          {project}
        </h1>
      )}
      <div className="flex max-w-full flex-wrap gap-2">
        <div className={`${BAR} flex max-w-full items-center gap-2.5 py-1 pl-2.5 pr-1 font-orbe-mono text-[12px]`} data-testid="controls">
          <span className={playing ? "text-orbe-fg" : "text-orbe-muted"} data-testid="state">
            {now.state}
          </span>
          <span className="truncate tabular-nums" data-testid="time">
            t = {seconds(now.t_ps)}
          </span>
          {now.speed === null ? null : (
            <span className="hidden text-orbe-muted min-[420px]:inline" data-testid="speed">
              {now.speed}
            </span>
          )}
          <button
            className="h-7 rounded border border-orbe-field-line bg-orbe-field px-3 text-orbe-fg enabled:hover:border-orbe-accent disabled:opacity-50"
            data-testid="play"
            disabled={ended}
            onClick={() => send({ cmd: playing ? "pause" : "play" })}
            type="button"
          >
            {playing ? "Pause" : "Play"}
          </button>
        </div>
        {hold === null || ended ? null : (
          <HoldButton
            className={`${BAR} px-3 py-1 font-orbe-mono text-[12px] hover:border-orbe-accent active:bg-orbe-accent/30`}
            key={hold.ref}
            target={{ press: () => send({ cmd: "press", ref: hold.ref }), release: () => send({ cmd: "release", ref: hold.ref }) }}
          >
            {hold.named ? `Hold to press ${hold.ref.slice(1)}` : "Hold to press"}
          </HoldButton>
        )}
      </div>
      {now.state === "paused" && waiting === now.t_ps ? (
        <div className={`${BAR} px-2.5 py-1 font-orbe-mono text-[12px]`} data-testid="paused-press" role="status">
          Paused. Press Play first.
        </div>
      ) : null}
      {now.warning === undefined ? null : (
        <button
          className="pointer-events-auto flex max-w-full items-start gap-1.5 rounded-md border border-orbe-warn bg-orbe-panel px-2.5 py-1 text-left font-orbe-mono text-[12px] leading-snug text-orbe-fg shadow-[0_4px_16px_rgba(0,0,0,0.25)] hover:bg-orbe-field"
          data-testid="newest-warning"
          onClick={onWarning}
          title={now.warning.message}
          type="button"
        >
          <span aria-hidden="true" className="mt-px grid h-4 w-4 shrink-0 place-items-center rounded-full bg-orbe-warn text-[11px] font-bold leading-none text-black">
            !
          </span>
          <span className="line-clamp-2 min-w-0 break-words">{now.warning.message}</span>
          {now.warning.count > 1 ? <span className="shrink-0 text-orbe-warn" data-testid="more-warnings">{`+${now.warning.count - 1}`}</span> : null}
        </button>
      )}
      {now.fault === undefined ? null : (
        <pre className="m-0 max-w-full whitespace-pre-wrap rounded-md bg-orbe-panel/90 p-2 font-orbe-mono text-[12px] text-orbe-bad" data-testid="fault">
          {now.fault}
        </pre>
      )}
    </div>
  );
}
