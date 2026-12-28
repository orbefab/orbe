// Where everything over the board sits. Notes stack along the top, the bar runs along the bottom, and
// over it stand the inputs and one card beside them, which a phone puts on top of them. It tells the
// camera which room that leaves for the board. No other file places anything.

import { type CSSProperties, type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Side } from "./desk";
import { useSize } from "./hooks";
import { freeRooms, MIN_ROOM_PX, type Rect } from "./view-fit";

/** Narrower than this, in CSS px, the view shows its card on top of the inputs, not beside them. */
export const PHONE_PX = 600;
/** Narrower than this, the bar's buttons stand closer. */
export const TIGHT_PX = 375;
/** From this width on, the bar has room for a line between its groups. */
export const ROOMY_PX = 900;
/** From this width on, the corner beside the bar has room for what turns the view. */
const WIDE_PX = 1100;
/** The inputs are at most this wide beside a card, in CSS px. */
const INPUTS_PX = 440;
/** What stands over the bar takes at most this share of the view's height. */
const SHARE = 0.5;
/** The camera keeps the board this far from the lower edge by itself, in CSS px. */
const CLEAR_PX = 64;
/** How long after a person's change the pieces may still take their size, in ms: a card reads its
 * values first. */
const SETTLE_MS = 600;
/** The gap between two things that stack, in CSS px. */
const GAP = 8;

export interface Size {
  readonly width: number;
  readonly height: number;
}

/** The width of the card beside the inputs, and the gap at the view's edges, in CSS px. */
const cardWidth = ({ width }: Size) => Math.round(Math.min(380, Math.max(260, width * 0.3)));
const gutter = (phone: boolean) => (phone ? 8 : 12);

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
  /** The list of inputs, and the one other card, which stands at `side`. */
  readonly inputs?: ReactNode;
  readonly card?: ReactNode;
  readonly side?: Side;
  /** The card is a stream of text, which on a phone leaves the inputs more of the height. */
  readonly stream?: boolean;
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

export function Overlay({ size, phone, head, inputs = null, card = null, side = "left", stream = false, turn, toast, bar, arranged = [], onFree }: OverlayProps) {
  const root = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState<HTMLElement | null>(null);
  const [barBox, setBarBox] = useState<HTMLElement | null>(null);
  const [turnBox, setTurnBox] = useState<HTMLElement | null>(null);
  const topHeight = useSize(top).height;
  const barHeight = useSize(barBox).height;
  const turnHeight = useSize(turnBox).height;
  // What neither card on a phone needs of their height, and how tall they stand on a wider view.
  const [spare, setSpare] = useState<HTMLElement | null>(null);
  const spareHeight = useSize(spare).height;
  const [row, setRow] = useState<HTMLElement | null>(null);
  const rowHeight = useSize(row).height;

  const edge = gutter(phone);
  const width = cardWidth(size);
  const underTop = topHeight === 0 ? edge : edge + topHeight + GAP;
  const onBar = edge + barHeight + GAP;
  // Over cards side by side the board keeps a room of its own, however low the view.
  const most = Math.max(0, Math.min(Math.round(size.height * SHARE), size.height - onBar - (phone ? underTop : Math.max(underTop, MIN_ROOM_PX + GAP))));
  const stack = [card, inputs].filter((each) => each !== null);
  const atRight = inputs !== null || (card !== null && side === "right");
  // Beside the bar where that leaves room, else over it and the cards on it.
  const beside = size.width >= WIDE_PX;
  const turnBottom = beside ? edge : onBar + (stack.length > 0 && phone ? most - spareHeight + GAP : atRight && rowHeight > 0 ? rowHeight + GAP : 0);
  // The inputs stand in the middle of the view, unless the card reaches that far.
  const toMiddle = Math.max(0, (size.width - INPUTS_PX) / 2 - edge - (card === null ? 0 : width + GAP));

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

  // The inputs end on the bar, so when text makes the card over them taller, what shows of the list
  // stays where it is and its top goes out of sight. Nothing moves under a finger. A card that opens
  // or a new size starts the list over from what it shows then.
  useEffect(() => {
    const list = phone ? root.current?.querySelector('[data-testid="inputs"]')?.parentElement : undefined;
    if (list == null) return;
    let was: number | null = null;
    const observer = new ResizeObserver(() => {
      if (was !== null && list.clientHeight < was) list.scrollTop += was - list.clientHeight;
      was = list.clientHeight;
    });
    observer.observe(list);
    return () => observer.disconnect();
  }, now);

  return (
    <div className="contents" ref={root}>
      <div className="pointer-events-none absolute z-10 flex flex-col items-start gap-2 empty:hidden" ref={setTop} style={{ top: edge, left: edge, right: edge }}>
        {head}
      </div>
      {phone || stack.length === 0 ? null : (
        <div className={`pointer-events-none absolute z-10 flex items-end gap-2 ${side === "left" ? "" : "flex-row-reverse"}`} ref={setRow} style={{ left: edge, right: edge, bottom: onBar }}>
          {card === null ? null : (
            <div className="flex shrink-0 flex-col" data-covers style={{ maxHeight: most, width, marginBottom: beside && side === "right" ? Math.max(0, edge + turnHeight + GAP - onBar) : 0 }}>
              {card}
            </div>
          )}
          {inputs === null ? null : (
            <div className="flex min-w-0 flex-1 flex-col" data-covers style={{ maxHeight: most, maxWidth: INPUTS_PX, [side === "left" ? "marginLeft" : "marginRight"]: toMiddle }}>
              {inputs}
            </div>
          )}
        </div>
      )}
      {turn === null ? null : (
        <div className="pointer-events-none absolute z-20" ref={setTurnBox} style={{ right: edge, bottom: turnBottom }}>
          {turn}
        </div>
      )}
      <div className="pointer-events-none absolute z-20 flex flex-col items-center justify-end gap-2" style={{ left: edge, right: edge, bottom: edge, maxHeight: size.height - underTop - edge }}>
        {!phone || stack.length === 0 ? null : (
          // Two cards share the height evenly, and one that needs less leaves the rest to the other. What
          // neither needs is the spare row on top.
          <div className="grid w-full shrink-0 auto-rows-[minmax(0,max-content)]" style={{ height: most, gridTemplateRows: `minmax(0, 1fr)${stream && stack.length > 1 ? " fit-content(40%)" : ""}` }}>
            <span ref={setSpare} />
            {stack.map((each, k) => (
              <div className={`flex min-h-0 flex-col ${k === 0 ? "" : "pt-2"}`} data-covers key={k}>
                {each}
              </div>
            ))}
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
