// Where everything over the board sits. Notes stack at the top left, cards on a rail at each side
// or one at a time over a phone's bar, the list of inputs over the bar, and the bar along the bottom. It tells the camera which
// room that leaves for the board. No other file places anything.

import { type CSSProperties, type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Rail } from "./desk";
import { useSize } from "./hooks";
import { freeRooms, type Rect } from "./view-fit";

/** Narrower than this, in CSS px, the view shows one card at a time over the bar. */
export const PHONE_PX = 600;
/** From this width on, the bar has room for a line between its groups. */
export const ROOMY_PX = 900;
/** From this width on, the corner beside the bar has room for what turns the view. */
const WIDE_PX = 1100;
/** The list of inputs is at most this wide, in CSS px. */
const INPUTS_PX = 440;
/** The list of inputs, and a phone's card, each take at most this share of the view's height. */
const CARD_SHARE = 0.44;
/** The camera keeps the board this far from the lower edge by itself, in CSS px. */
const CLEAR_PX = 64;
/** How long after a person's change the pieces may still take their size, in ms: a card reads its
 * values, and a rail folds what has no room. */
const SETTLE_MS = 600;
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
  /** The project's name and what the session says. */
  readonly head?: ReactNode;
  /** Each rail's cards, on a stage wide enough for them. */
  readonly rails?: Readonly<Record<Rail, ReactNode>> | null;
  /** How tall each rail may grow, for the card that folds when it runs out. */
  readonly onRails?: (heights: Readonly<Record<Rail, number>>) => void;
  /** The one card a phone shows. */
  readonly solo?: ReactNode;
  /** The list of inputs. */
  readonly inputs?: ReactNode;
  /** What turns the view, in the corner over the bar, or null for none. */
  readonly turn: ReactNode;
  /** What fades by itself, and what went wrong, over the bar. */
  readonly toast: ReactNode;
  readonly bar: ReactNode;
  /** What a person arranged, such as the cards they opened. The board is fitted again when one of
   * these or the view's size changes, and never because a card's own text did. */
  readonly arranged?: readonly unknown[];
  /** The rooms the board may sit in, or null for the whole view. */
  readonly onFree: (rooms: readonly Rect[] | null) => void;
}

export function Overlay({ size, phone, head, rails = null, onRails, solo = null, inputs = null, turn, toast, bar, arranged = [], onFree }: OverlayProps) {
  const root = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState<HTMLElement | null>(null);
  const [barBox, setBarBox] = useState<HTMLElement | null>(null);
  const [turnBox, setTurnBox] = useState<HTMLElement | null>(null);
  const [list, setList] = useState<HTMLElement | null>(null);
  const [left, setLeft] = useState<HTMLElement | null>(null);
  const [right, setRight] = useState<HTMLElement | null>(null);
  const topHeight = useSize(top).height;
  const barHeight = useSize(barBox).height;
  const turnHeight = useSize(turnBox).height;
  const [soloBox, setSoloBox] = useState<HTMLElement | null>(null);
  const soloHeight = useSize(soloBox).height;
  const listHeight = useSize(list).height;
  const leftHeight = useSize(left).height;
  const rightHeight = useSize(right).height;
  useEffect(() => onRails?.({ left: leftHeight, right: rightHeight }), [onRails, leftHeight, rightHeight]);

  const edge = gutter(phone);
  const width = railWidth(size);
  // Where the list does not fit between the two rails, they end over it.
  const overBar = edge + barHeight + GAP + (listHeight > 0 && size.width < 2 * width + INPUTS_PX + 4 * edge ? listHeight + GAP : 0);
  // Beside the bar where that leaves room, else over it, and over a phone's card.
  const turnBottom = size.width >= WIDE_PX ? edge : overBar + (soloHeight === 0 ? 0 : soloHeight + GAP);
  const underTop = topHeight === 0 ? edge : edge + topHeight + GAP;

  // The room this leaves, measured after each layout and whenever a piece changes size.
  // `data-covers` marks what the board keeps clear of, and `data-corner` what only takes a corner.
  const shown = useRef<readonly Rect[] | null>(null);
  const settling = useRef({ for: [] as readonly unknown[], timer: 0, on: false });
  const now = [size.width, size.height, phone, ...arranged];
  const measure = useCallback(() => {
    if (!settling.current.on) return;
    const box = root.current?.parentElement?.getBoundingClientRect();
    if (root.current === null || box === undefined || size.width === 0) return;
    const over = root.current;
    const rects = (of: string) =>
      [...over.querySelectorAll(of)]
        .map((node) => node.getBoundingClientRect())
        .filter((at) => at.width > 0 && at.height > 0)
        .map((at): Rect => ({ x: at.left - box.left, y: at.top - box.top, width: at.width, height: at.height }));
    const [covered, corner] = [rects("[data-covers]"), rects("[data-corner]")];
    const floor = size.height - edge - barHeight;
    let next: readonly Rect[] | null = null;
    if (phone && covered.length > 0) {
      const from = topHeight === 0 ? 0 : edge + topHeight;
      next = freeRooms({ x: 0, y: from, width: size.width, height: Math.max(0, Math.min(floor, ...covered.map((at) => at.y)) - from) }, corner);
    } else if (covered.length + corner.length > 0 || size.height - floor > CLEAR_PX) {
      next = freeRooms({ x: 0, y: 0, width: size.width, height: floor }, [...covered, ...corner]);
    }
    const was = shown.current;
    if (was === next || (was !== null && next !== null && roomsKey(was) === roomsKey(next))) return;
    shown.current = next;
    onFree(next);
  }, [barHeight, edge, onFree, phone, size, topHeight]);
  useLayoutEffect(() => {
    const last = settling.current;
    if (now.length !== last.for.length || now.some((each, k) => each !== last.for[k])) {
      window.clearTimeout(last.timer);
      settling.current = { for: now, timer: window.setTimeout(() => (settling.current.on = false), SETTLE_MS), on: true };
    }
    measure();
  });
  useEffect(() => {
    const observer = new ResizeObserver(() => measure());
    for (const node of root.current?.querySelectorAll("[data-covers], [data-corner]") ?? []) observer.observe(node);
    return () => observer.disconnect();
  });

  const rail = (side: Rail) => (
    <div className="flex max-h-full min-h-0 flex-col gap-2 empty:hidden" data-covers data-rail={side}>
      {rails?.[side]}
    </div>
  );
  return (
    <div className="contents" ref={root}>
      <div className="pointer-events-none absolute z-10 flex flex-col items-start gap-2 empty:hidden" ref={setTop} style={{ top: edge, left: edge, right: phone ? edge : width + 2 * edge }}>
        {head}
      </div>
      {rails === null ? null : (
        <>
          <div className="pointer-events-none absolute z-10 flex flex-col justify-end" ref={setLeft} style={{ left: edge, top: underTop, bottom: overBar, width }}>
            {rail("left")}
          </div>
          <div className="pointer-events-none absolute z-10 flex flex-col" ref={setRight} style={{ right: edge, top: edge, bottom: turnHeight === 0 ? overBar : Math.max(overBar, turnBottom + turnHeight + GAP), width }}>
            {rail("right")}
          </div>
        </>
      )}
      {turn === null ? null : (
        <div className="pointer-events-none absolute z-20" ref={setTurnBox} style={{ right: edge, bottom: turnBottom }}>
          {turn}
        </div>
      )}
      <div className="pointer-events-none absolute z-20 flex flex-col items-center justify-end gap-2" style={{ left: edge, right: edge, bottom: edge, maxHeight: size.height - underTop - edge }}>
        {solo === null ? null : (
          <div className="flex min-h-24 w-full shrink-999 flex-col" data-covers ref={setSoloBox} style={{ maxHeight: Math.round(size.height * CARD_SHARE) }}>
            {solo}
          </div>
        )}
        {inputs === null ? null : (
          <div className="relative flex min-h-14 w-full flex-col" ref={setList} style={{ maxHeight: Math.round(size.height * CARD_SHARE), maxWidth: phone ? undefined : INPUTS_PX }}>
            {inputs}
          </div>
        )}
        <div className={`relative flex max-w-full shrink-0 justify-center ${phone ? "w-full" : ""}`} ref={setBarBox}>
          <div className="absolute bottom-full z-10 mb-2 flex w-max max-w-[calc(100vw-1.5rem)] flex-col items-center gap-2 empty:hidden">{toast}</div>
          {bar}
        </div>
      </div>
    </div>
  );
}
