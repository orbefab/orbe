// The ways to turn, move and zoom the view without the marker: keys, and a second tap on a spot.
import { type PointerEvent as ReactPointerEvent, useEffect, useRef } from "react";
import type { Place, Side } from "./sides";
import type { Turn } from "./turn";

/** What a person types into or moves with the arrows, whose keys are its own. */
const OWN = "input, textarea, select, [contenteditable=true], [role=slider], [role=radio], [role=tab], [role=listbox], [role=menu]";
/** A turn in radians, a move in heights of the view and a zoom, for one press of a key. A held key
 * repeats, in steps that add up to an even turn. */
const FIRST = { turn: Math.PI / 12, move: 0.08, zoom: 1.25 };
const HELD = { turn: Math.PI / 60, move: 0.02, zoom: 1.05 };
const WAY: Readonly<Record<string, readonly [x: number, y: number]>> = { arrowleft: [-1, 0], arrowright: [1, 0], arrowup: [0, 1], arrowdown: [0, -1] };
const PLACES: Readonly<Record<string, Place>> = { t: "top", f: "home", u: "below" };

/** The arrows turn the view, with Shift they move it, and plus and minus zoom. T goes to the top and
 * back, U below and back, and F frames the whole build. On a page that scrolls the arrows are the
 * page's until something in the view has the focus. */
export function useTurnKeys(turn: Turn, box: HTMLElement | null, pageScroll: boolean, below: boolean): void {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target instanceof HTMLElement ? event.target : null;
      if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || box?.closest("[inert]") != null || target?.closest(OWN) != null) return;
      const key = event.key.toLowerCase();
      const place = PLACES[key];
      if (place !== undefined && !event.repeat) {
        if (place !== "below" || below) turn.go(place);
        return;
      }
      const step = event.repeat ? HELD : FIRST;
      const way = WAY[key];
      const zoom = key === "+" || key === "=" ? step.zoom : key === "-" || key === "_" ? 1 / step.zoom : null;
      if ((way === undefined && zoom === null) || (pageScroll && box?.contains(target) !== true)) return;
      event.preventDefault();
      if (zoom !== null) turn.zoom(zoom);
      else if (way !== undefined && event.shiftKey) turn.move(-way[0] * step.move, way[1] * step.move);
      // The eye goes where the arrow points.
      else if (way !== undefined) turn.turn(-way[0] * step.turn, way[1] * step.turn);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [below, box, pageScroll, turn]);
}

const TAP_MS = 320;
const TAP_PX = 24;

/** Two quick taps on a spot go closer to it, and two more show the whole build. `takes` says that
 * the thing under the pointer answers a press itself, such as a button on the board. */
export function useCloser(turn: Turn, box: HTMLElement | null, takes: () => boolean, onCloser: () => void): void {
  const latest = useRef({ takes, onCloser });
  latest.current = { takes, onCloser };
  useEffect(() => {
    if (box === null) return;
    let down = { x: 0, y: 0, at: 0, alone: false };
    let last = { x: 0, y: 0, at: Number.NEGATIVE_INFINITY };
    const near = (a: { x: number; y: number }, event: PointerEvent, px: number) => Math.hypot(a.x - event.clientX, a.y - event.clientY) < px;
    const onDown = (event: PointerEvent) => {
      down = { x: event.clientX, y: event.clientY, at: event.timeStamp, alone: event.isPrimary && event.button === 0 && event.target instanceof HTMLCanvasElement };
    };
    const onUp = (event: PointerEvent) => {
      const tap = down.alone && event.isPrimary && near(down, event, 8) && event.timeStamp - down.at < TAP_MS && !latest.current.takes();
      if (tap && near(last, event, TAP_PX) && event.timeStamp - last.at < TAP_MS) {
        last = { x: 0, y: 0, at: Number.NEGATIVE_INFINITY };
        turn.closer(event.clientX, event.clientY);
        // The second click still comes, and picks what is under it.
        window.setTimeout(() => latest.current.onCloser(), 50);
      } else last = { x: event.clientX, y: event.clientY, at: tap ? event.timeStamp : Number.NEGATIVE_INFINITY };
    };
    box.addEventListener("pointerdown", onDown, { capture: true });
    box.addEventListener("pointerup", onUp, { capture: true });
    return () => {
      box.removeEventListener("pointerdown", onDown, { capture: true });
      box.removeEventListener("pointerup", onUp, { capture: true });
    };
  }, [box, turn]);
}

/** A hand has to move this far before a press on the marker becomes a drag, in CSS px. */
const SLOP = { mouse: 3, touch: 7 };

/** Props for a marker that follows a drag. A press that stays where it began is left to the button
 * under it, and `drag` hears the rest. */
export function useMarkerDrag(turn: Turn, drag: (event: PointerEvent, dx: number, dy: number) => void) {
  const from = useRef<{ id: number; x: number; y: number; moved: boolean } | null>(null);
  const end = (event: ReactPointerEvent<HTMLElement>) => {
    // A finger's hold passes from the button to the marker as the drag begins, which is no end.
    if (from.current?.id !== event.pointerId || (event.type === "lostpointercapture" && event.target !== event.currentTarget)) return;
    from.current = null;
    turn.hold(false);
  };
  return {
    onPointerDown: (event: ReactPointerEvent<HTMLElement>) => {
      if (event.button !== 0 || !event.isPrimary) return;
      from.current = { id: event.pointerId, x: event.clientX, y: event.clientY, moved: false };
    },
    onPointerMove: (event: ReactPointerEvent<HTMLElement>) => {
      const at = from.current;
      if (at === null || at.id !== event.pointerId) return;
      const [dx, dy] = [event.clientX - at.x, event.clientY - at.y];
      if (!at.moved) {
        if (Math.hypot(dx, dy) < (event.pointerType === "mouse" ? SLOP.mouse : SLOP.touch)) return;
        at.moved = true;
        // From here the marker has the pointer, so the button under it hears no click.
        event.currentTarget.setPointerCapture(event.pointerId);
        turn.hold(true);
      }
      at.x = event.clientX;
      at.y = event.clientY;
      drag(event.nativeEvent, dx, dy);
    },
    onPointerUp: end,
    onPointerCancel: end,
    onLostPointerCapture: end,
  };
}

/** The sides a build has, in the order a person names them. */
export const sidesOf = (below: boolean): readonly Side[] => (below ? ["top", "front", "right", "back", "left", "below"] : ["top", "front", "right", "back", "left"]);
