// A cube that stands as the build does. Each side it shows is a button, and a drag on it turns the
// view. It is plain elements laid out in 3D by the browser, so it draws nothing in the scene.
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { sidesOf, useMarkerDrag } from "./hands";
import { type Side, SIDES } from "./sides";
import type { Turn } from "./turn";

/** Where each side sits on the cube, and how much light it gets: the top the most. */
const FACE: Readonly<Record<Side, { readonly turn: string; readonly fill: string }>> = {
  top: { turn: "rotateX(90deg)", fill: "var(--turn-top)" },
  front: { turn: "", fill: "var(--turn-front)" },
  right: { turn: "rotateY(90deg)", fill: "var(--turn-side)" },
  back: { turn: "rotateY(180deg)", fill: "var(--turn-front)" },
  left: { turn: "rotateY(-90deg)", fill: "var(--turn-side)" },
  // Its letters stand upright for an eye that went round the back.
  below: { turn: "rotateX(-90deg) rotateZ(180deg)", fill: "var(--turn-top)" },
};

/** How far a drag of 1 px turns the view, in radians: the cube's corners stay under the finger. */
const perPx = (size: number) => 2 / (size * 1.7);

export function Cube({ turn, size, below }: { turn: Turn; size: number; below: boolean }) {
  const block = useRef<HTMLDivElement>(null);
  /** The side the keyboard is on, named beside the cube since it may face away. */
  const [named, setNamed] = useState<Side | null>(null);
  const { side } = useSyncExternalStore(turn.onSeen, turn.seen);
  useEffect(
    () =>
      turn.onPose(({ rotation: { elements: m } }) => {
        if (block.current === null) return;
        // The page's y points down and the scene's up, so what crosses the two changes its sign.
        const css = [m[0], -m[1], m[2], 0, -m[4], m[5], -m[6], 0, m[8], -m[9], m[10], 0, 0, 0, 0, 1];
        block.current.style.transform = `matrix3d(${css.map((value) => value.toFixed(5)).join(",")})`;
      }),
    [turn],
  );
  const hand = useMarkerDrag(turn, (_, dx, dy) => turn.turn(dx * perPx(size), dy * perPx(size)));
  const room = Math.round(size * 1.7);
  return (
    <div
      aria-label="Turn the view"
      className="relative grid cursor-grab place-items-center active:cursor-grabbing"
      data-testid="turn-cube"
      role="group"
      style={{ width: room, height: room, perspective: size * 7, touchAction: "none" }}
      {...hand}
    >
      {named === null ? null : (
        <span aria-hidden="true" className="pointer-events-none absolute bottom-full rounded-full bg-orbe-fg px-2.5 py-1 font-orbe font-semibold text-orbe-ground text-xs" data-testid="turn-named">
          {SIDES[named].name}
        </span>
      )}
      {/* On its edge, as from the top, the block itself would take a press on the cube's middle line. */}
      <div className="pointer-events-none relative" ref={block} style={{ width: size, height: size, transformStyle: "preserve-3d" }}>
        {(Object.keys(FACE) as Side[]).map((each) => {
          const at = `${FACE[each].turn} translateZ(${size / 2}px)`;
          const look = { transform: at, backfaceVisibility: "hidden", background: FACE[each].fill, boxShadow: "inset 0 0 0 1px var(--turn-edge)", borderRadius: size * 0.08 } as const;
          // The underside of a build with nothing on it is no place to go.
          if (!sidesOf(below).includes(each)) return <span aria-hidden="true" className="absolute inset-0" key={each} style={look} />;
          return (
            <button
              aria-label={`${SIDES[each].name} view`}
              aria-pressed={side === each}
              className="pointer-events-auto absolute inset-0 grid cursor-[inherit] select-none place-items-center p-0 font-orbe font-semibold text-(--turn-word) leading-none hover:text-orbe-fg aria-pressed:text-orbe-fg"
              data-testid={`turn-${each}`}
              key={each}
              onBlur={() => setNamed(null)}
              onFocus={(event) => setNamed(event.currentTarget.matches(":focus-visible") ? each : null)}
              onClick={() => turn.go(each)}
              style={{ ...look, fontSize: size * 0.27 }}
              type="button"
            >
              {SIDES[each].name}
            </button>
          );
        })}
      </div>
    </div>
  );
}
