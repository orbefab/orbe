// Where everything over the board sits. Notes stack at the top left, cards on a rail at each side
// or one at a time over a phone's bar, the inputs over the bar, and the bar along the bottom. It tells the camera which
// room that leaves for the board. No other file places anything.

import { type CSSProperties, type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Rail } from "./desk";
import { useSize } from "./hooks";
import { freeRooms, type Rect } from "./view-fit";

/** Narrower than this, in CSS px, the view shows one card at a time over the bar. */
export const PHONE_PX = 600;
/** The list of inputs is at most this wide, in CSS px. */
const INPUTS_PX = 440;
/** The list of inputs takes at most this share of the view's height, and a phone's card at most this share of the view's height. */
const CARD_SHARE = 0.44;
/** The height of the row of views over the board and the gap under it, in CSS px. */
export const ROW_PX = 48;
/** The gap between two things that stack, in CSS px. */
const GAP = 8;

export interface Size {
  readonly width: number;
  readonly height: number;
}

/** The width of a rail of cards and the gap at the view's edges, in CSS px. */
export const railWidth = ({ width }: Size) => Math.round(Math.min(380, Math.max(260, width * 0.3)));
export const gutter = (phone: boolean) => (phone ? 8 : 12);

/** Where More's menu sits, measured from the bar, which stands in the middle of the view. It opens
 * over More, the bar's last button, with their right edges in line. When that would pass the view's
 * left gap, it starts at that gap, so the whole menu shows at any width of the bar, of the view and
 * of the text. The lengths in rem are the bar's padding and More's height, and the gaps the menu
 * keeps above More and below the view's top. */
export function menuPlace({ width, height }: Size): CSSProperties {
  const room = width - 2 * gutter(width < PHONE_PX);
  const wide = `min(15rem, ${room}px)`;
  return {
    width: wide,
    left: `max(50% - ${room / 2}px, 100% - 0.375rem - ${wide})`,
    bottom: "3.375rem",
    maxHeight: `calc(${height}px - 5.25rem)`,
  };
}

/** The rooms, rounded to whole pixels, as one string, so a move under 1 px measures as no move. */
const roomsKey = (rooms: readonly Rect[]): string => rooms.map(({ x, y, width, height }) => [x, y, width, height].map(Math.round).join(",")).join(" ");

export interface OverlayProps {
  readonly size: Size;
  readonly phone: boolean;
  /** What the row of views takes of the top. */
  readonly inset?: number;
  /** What the session says. */
  readonly head?: ReactNode;
  /** Each rail's cards, on a stage wide enough for them. */
  readonly rails?: Readonly<Record<Rail, ReactNode>> | null;
  /** How tall each rail may grow, for the card that folds when it runs out. */
  readonly onRails?: (heights: Readonly<Record<Rail, number>>) => void;
  /** The one card a phone shows. */
  readonly solo?: ReactNode;
  /** The list of inputs, and the way back over its corner. */
  readonly inputs?: ReactNode;
  readonly back?: ReactNode;
  readonly pad: ReactNode;
  /** What fades by itself, and what went wrong, over the bar. */
  readonly toast: ReactNode;
  readonly bar: ReactNode;
  /** The rooms the board may sit in, or null for the whole view. */
  readonly onFree: (rooms: readonly Rect[] | null) => void;
}

export function Overlay({ size, phone, inset = 0, head, rails = null, onRails, solo = null, inputs = null, back = null, pad, toast, bar, onFree }: OverlayProps) {
  const root = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState<HTMLElement | null>(null);
  const [barBox, setBarBox] = useState<HTMLElement | null>(null);
  const [padBox, setPadBox] = useState<HTMLElement | null>(null);
  const [list, setList] = useState<HTMLElement | null>(null);
  const [left, setLeft] = useState<HTMLElement | null>(null);
  const [right, setRight] = useState<HTMLElement | null>(null);
  const topHeight = useSize(top).height;
  const barHeight = useSize(barBox).height;
  const padHeight = useSize(padBox).height;
  const listHeight = useSize(list).height;
  const leftHeight = useSize(left).height;
  const rightHeight = useSize(right).height;
  useEffect(() => onRails?.({ left: leftHeight, right: rightHeight }), [onRails, leftHeight, rightHeight]);

  const edge = gutter(phone);
  const width = railWidth(size);
  // Two rails and the list need not fit side by side. The rails then end over the list.
  const overBar = edge + barHeight + GAP + (size.width < 2 * width + INPUTS_PX + 4 * edge && listHeight > 0 ? listHeight + GAP : 0);
  const underTop = inset + (topHeight === 0 ? edge : edge + topHeight + GAP);

  // The room this leaves, measured after each layout and whenever a piece changes size.
  // `data-covers` marks what the board keeps clear of.
  const shown = useRef<readonly Rect[] | null>(null);
  const measure = useCallback(() => {
    const box = root.current?.parentElement?.getBoundingClientRect();
    if (root.current === null || box === undefined || size.width === 0) return;
    const covered = [...root.current.querySelectorAll("[data-covers]")]
      .map((node) => node.getBoundingClientRect())
      .filter((at) => at.width > 0 && at.height > 0)
      .map((at): Rect => ({ x: at.left - box.left, y: at.top - box.top, width: at.width, height: at.height }));
    const floor = size.height - edge - barHeight;
    let next: readonly Rect[] | null = null;
    if (phone && covered.length > 0) {
      const from = inset + (topHeight === 0 ? 0 : edge + topHeight);
      next = [{ x: 0, y: from, width: size.width, height: Math.max(0, Math.min(floor, ...covered.map((at) => at.y)) - from) }];
    } else if (covered.length > 0) {
      next = freeRooms({ x: 0, y: 0, width: size.width, height: floor }, covered);
    }
    const was = shown.current;
    if (was === next || (was !== null && next !== null && roomsKey(was) === roomsKey(next))) return;
    shown.current = next;
    onFree(next);
  }, [barHeight, edge, inset, onFree, phone, size, topHeight]);
  useLayoutEffect(measure);
  useEffect(() => {
    const observer = new ResizeObserver(() => measure());
    for (const node of root.current?.querySelectorAll("[data-covers]") ?? []) observer.observe(node);
    return () => observer.disconnect();
  });

  const rail = (side: Rail) => (
    <div className="flex max-h-full min-h-0 flex-col gap-2 empty:hidden" data-covers data-rail={side}>
      {rails?.[side]}
    </div>
  );
  return (
    <div className="contents" ref={root}>
      <div className="pointer-events-none absolute z-10 flex flex-col items-start gap-2 empty:hidden" ref={setTop} style={{ top: edge + inset, left: edge, right: phone ? edge : width + 2 * edge }}>
        {head}
      </div>
      {rails === null ? null : (
        <>
          <div className="pointer-events-none absolute z-10 flex flex-col justify-end" ref={setLeft} style={{ left: edge, top: underTop, bottom: overBar, width }}>
            {rail("left")}
          </div>
          <div className="pointer-events-none absolute z-10 flex flex-col" ref={setRight} style={{ right: edge, top: edge, bottom: overBar + (padHeight === 0 ? 0 : padHeight + GAP), width }}>
            {rail("right")}
          </div>
        </>
      )}
      <div className="pointer-events-none absolute z-20 flex flex-col items-center justify-end gap-2" style={{ left: edge, right: edge, bottom: edge, maxHeight: size.height - underTop - edge }}>
        {pad === null ? null : (
          <div className="shrink-0 self-end" data-covers ref={setPadBox}>
            {pad}
          </div>
        )}
        {solo === null ? null : (
          <div className="flex min-h-24 w-full flex-col" data-covers style={{ maxHeight: Math.round(size.height * CARD_SHARE) }}>
            {solo}
          </div>
        )}
        <div className="relative flex min-h-0 w-full flex-col items-center gap-2">
          <div className="absolute bottom-full z-10 mb-2 flex w-max max-w-[calc(100vw-1.5rem)] flex-col items-center gap-2 empty:hidden">{toast}</div>
          {back === null ? null : <div className="flex w-full shrink-0 justify-end" style={{ maxWidth: phone ? undefined : INPUTS_PX }}>{back}</div>}
          {inputs === null ? null : (
            <div className="flex min-h-14 w-full flex-col" data-covers ref={setList} style={{ maxHeight: Math.round(size.height * CARD_SHARE), maxWidth: phone ? undefined : INPUTS_PX }}>
              {inputs}
            </div>
          )}
          <div className={`flex max-w-full shrink-0 justify-center ${phone ? "w-full" : ""}`} ref={setBarBox}>
            {bar}
          </div>
        </div>
      </div>
    </div>
  );
}
