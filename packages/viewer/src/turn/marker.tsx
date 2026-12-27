// The small thing in the view's corner that shows how the build stands and turns it, and the house
// beside it once the view has left the one it opened with.
import { House } from "lucide-react";
import { type CSSProperties, useSyncExternalStore } from "react";
import { Cube } from "./cube";
import { Disc } from "./disc";
import type { Turn } from "./turn";

/** The two forms, to choose from while it is a trial. */
export const MARKERS = ["cube", "disc"] as const;
export type Marker = (typeof MARKERS)[number];

let current: Marker | undefined;
const listeners = new Set<() => void>();
export function marker(): Marker {
  const asked = new URLSearchParams(window.location.search).get("marker");
  current ??= MARKERS.find((each) => each === asked) ?? "cube";
  return current;
}
export function setMarker(next: Marker): void {
  current = next;
  for (const listener of listeners) listener();
}
export const useMarker = (): Marker =>
  useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, marker);

/** The greys of the brand's window, so the marker is dark where the cards are and light where they are. */
const GREYS = {
  "--turn-top": "color-mix(in oklab, var(--screen-lift), white 18%)",
  "--turn-front": "var(--screen-lift)",
  "--turn-side": "color-mix(in oklab, var(--screen-lift), black 14%)",
  "--turn-edge": "color-mix(in oklab, var(--screen-foreground) 16%, transparent)",
  "--turn-word": "color-mix(in oklab, var(--screen-foreground) 90%, var(--screen-lift))",
  filter: "drop-shadow(0 3px 7px rgb(0 0 0 / 0.38))",
} as CSSProperties;

/** `small` is for a phone or a low frame. `below` is a build with something to see from below. */
export function TurnMarker({ turn, small, below }: { turn: Turn; small: boolean; below: boolean }) {
  const kind = useMarker();
  const { home } = useSyncExternalStore(turn.onSeen, turn.seen);
  return (
    <div className="pointer-events-auto relative" style={GREYS}>
      <div data-corner>{kind === "cube" ? <Cube below={below} size={small ? 50 : 60} turn={turn} /> : <Disc below={below} size={small ? 100 : 112} turn={turn} />}</div>
      <button
        aria-label="Show the whole build (F)"
        className={`absolute grid size-9 place-items-center rounded-full bg-orbe-panel text-orbe-muted transition-opacity hover:text-orbe-fg ${home ? "pointer-events-none opacity-0" : ""} ${small ? "right-0 bottom-full mb-1" : "right-full bottom-0 mr-1"}`}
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
