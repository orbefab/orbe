// The view's corner: the house, once the view has left the one it opened with, and the cube that
// shows how the build stands and turns it, for a person who asks for it in More.
import { House } from "lucide-react";
import { type CSSProperties, useSyncExternalStore } from "react";
import { Cube } from "./cube";
import { storedWord } from "../stored";
import type { Turn } from "./turn";

const KEY = "orbe-viewer-cube";
let on = storedWord.get(KEY) === "on";
const listeners = new Set<() => void>();

/** Whether the cube shows, as More's View cube last left it. */
export const useCube = (): boolean =>
  useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => on,
  );

export function showCube(next: boolean): void {
  on = next;
  storedWord.set(KEY, next ? "on" : "off");
  for (const listener of listeners) listener();
}

/** The greys of the brand's window, so the marker is dark where the cards are and light where they are. */
const GREYS = {
  "--turn-top": "color-mix(in oklab, var(--screen-lift), white 18%)",
  "--turn-front": "var(--screen-lift)",
  "--turn-side": "color-mix(in oklab, var(--screen-lift), black 14%)",
  "--turn-edge": "color-mix(in oklab, var(--screen-foreground) 16%, transparent)",
  "--turn-word": "color-mix(in oklab, var(--screen-foreground) 90%, var(--screen-lift))",
  filter: "drop-shadow(0 3px 7px rgb(0 0 0 / 0.38))",
} as CSSProperties;

/** `small` is for a phone or a low frame. */
export function TurnMarker({ turn, small }: { turn: Turn; small: boolean }) {
  const cube = useCube();
  const { home } = useSyncExternalStore(turn.onSeen, turn.seen);
  const beside = small ? "right-0 bottom-full mb-1" : "right-full bottom-0 mr-1";
  return (
    <div className={`relative ${home && !cube ? "" : "pointer-events-auto"}`} style={GREYS}>
      {cube ? (
        <div data-corner>
          <Cube size={small ? 50 : 60} turn={turn} />
        </div>
      ) : null}
      <button
        aria-label="Show the whole build (F)"
        className={`grid size-10 place-items-center rounded-full bg-orbe-panel text-orbe-muted transition-opacity hover:text-orbe-fg ${home ? "pointer-events-none opacity-0" : ""} ${cube ? `absolute ${beside}` : ""}`}
        data-testid="turn-home"
        inert={home}
        onClick={() => turn.go("home")}
        style={{ boxShadow: "inset 0 0 0 1px var(--turn-edge)" }}
        title="Show the whole build (F)"
        type="button"
      >
        <House aria-hidden="true" className="size-[1.125rem]" />
      </button>
    </div>
  );
}
