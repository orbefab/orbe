// The build's place on the table as a small plan, with a dot where the eye stands: in the middle over
// the build, at the rim beside it. A press on a name goes there, and the dot follows a finger.
import { useEffect, useRef, useSyncExternalStore } from "react";
import { sidesOf, useMarkerDrag } from "./hands";
import { POLE, type Side, SIDES } from "./sides";
import type { Turn } from "./turn";

/** The lowest the eye stands at the rim, from straight up, in radians. */
const RIM = (82 * Math.PI) / 180;
/** Where each name sits and the part of the disc that is its button, in shares of the disc. */
const SLICE: Readonly<Partial<Record<Side, { readonly clip: string; readonly at: string }>>> = {
  front: { clip: "polygon(50% 50%, 100% 100%, 0 100%)", at: "items-end justify-center pb-[7%]" },
  back: { clip: "polygon(50% 50%, 0 0, 100% 0)", at: "items-start justify-center pt-[7%]" },
  left: { clip: "polygon(50% 50%, 0 100%, 0 0)", at: "items-center justify-start pl-[6%]" },
  right: { clip: "polygon(50% 50%, 100% 0, 100% 100%)", at: "items-center justify-end pr-[6%]" },
};

export function Disc({ turn, size, below }: { turn: Turn; size: number; below: boolean }) {
  const disc = useRef<HTMLDivElement>(null);
  const eye = useRef<HTMLSpanElement>(null);
  const { side } = useSyncExternalStore(turn.onSeen, turn.seen);
  const reach = size / 2 - 7;
  useEffect(
    () =>
      turn.onPose(({ polar, azimuth }) => {
        const node = eye.current;
        if (node === null) return;
        const under = polar > Math.PI / 2;
        const out = Math.min(1, (under ? Math.PI - polar : polar) / RIM) * reach;
        node.style.transform = `translate(${(Math.sin(azimuth) * out).toFixed(2)}px, ${(Math.cos(azimuth) * out).toFixed(2)}px)`;
        // Below the table the dot is hollow.
        node.style.background = under ? "var(--turn-front)" : "var(--color-orbe-accent)";
      }),
    [reach, turn],
  );
  const hand = useMarkerDrag(turn, (event) => {
    const box = disc.current?.getBoundingClientRect();
    if (box === undefined) return;
    const [x, y] = [event.clientX - box.left - size / 2, event.clientY - box.top - size / 2];
    turn.toward(Math.max(POLE, Math.min(1, Math.hypot(x, y) / reach) * RIM), Math.atan2(x, y));
  });
  const word = "font-orbe font-semibold leading-none text-(--turn-word) hover:text-orbe-fg aria-pressed:text-orbe-fg";
  const button = (each: Side, className: string, style: React.CSSProperties) => (
    <button aria-label={`${SIDES[each].name} view`} aria-pressed={side === each} className={`${word} ${className}`} data-testid={`turn-${each}`} key={each} onClick={() => turn.go(each)} style={{ fontSize: size * 0.108, ...style }} type="button">
      {SIDES[each].name}
    </button>
  );
  return (
    <div aria-label="Turn the view" className="grid justify-items-center gap-1" data-testid="turn-disc" role="group">
      <div className="relative cursor-grab select-none rounded-full active:cursor-grabbing" ref={disc} style={{ width: size, height: size, background: "var(--turn-front)", boxShadow: "inset 0 0 0 1px var(--turn-edge)", touchAction: "none" }} {...hand}>
        {sidesOf(false).map((each) => {
          const slice = SLICE[each];
          return slice === undefined ? null : button(each, `absolute inset-0 flex cursor-[inherit] rounded-full p-0 ${slice.at}`, { clipPath: slice.clip });
        })}
        {button("top", "absolute inset-0 m-auto grid cursor-[inherit] place-items-center rounded-[18%] p-0", { width: size * 0.32, height: size * 0.26, background: "var(--turn-top)", boxShadow: "inset 0 0 0 1px var(--turn-edge)" })}
        <span aria-hidden="true" className="pointer-events-none absolute inset-0 m-auto size-3 rounded-full" ref={eye} style={{ boxShadow: "0 0 0 2px var(--color-orbe-accent), 0 0 0 3.5px var(--turn-front)" }} />
      </div>
      {below ? button("below", "min-h-7 rounded-full px-3", { background: "var(--turn-front)", boxShadow: "inset 0 0 0 1px var(--turn-edge)" }) : null}
    </div>
  );
}
