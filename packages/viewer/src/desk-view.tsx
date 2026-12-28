// What the bar holds beside Play: the chips that open the cards, and More.

import { Ellipsis } from "lucide-react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { BackgroundChoice } from "./background-choice";
import { Badge } from "./cards";
import { type CardId, CARDS, type Desk, type DeskAction } from "./desk";
import { type Full, FullButton } from "./full";
import { menuPlace, type Size } from "./overlay";
import { PANEL } from "./play-bar";
import { showCube, useCube } from "./turn/marker";

/** The bar over the view's lower edge. What does not fit its width goes on a second row, so
 * nothing in it is ever cut or scrolled out of sight. `full` spans the view. */
export function Bar({ full = false, children }: { full?: boolean; children: ReactNode }) {
  return (
    <div className={`${PANEL} relative flex max-w-full flex-wrap items-center gap-1.5 rounded-orbe-bar p-1.5 ${full ? "w-full" : "w-fit"}`} data-testid="bar">
      {children}
    </div>
  );
}

/** Stands where Play will, until the simulator is in. */
export const Starting = () => (
  <span className="flex min-h-9 items-center gap-2.5 px-2.5 text-sm font-semibold" data-testid="starting" role="status">
    <span aria-hidden="true" className="size-4 shrink-0 animate-spin rounded-full border-2 border-orbe-lift border-t-orbe-fg motion-reduce:animate-none" />
    Loading the simulator…
  </span>
);

/** The line between two groups of the bar. */
export const Rule = () => <span aria-hidden="true" className="h-6 w-px shrink-0 bg-orbe-line" />;

const TOOL = "grid size-9 shrink-0 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg aria-expanded:bg-orbe-field aria-expanded:text-orbe-fg";

const CHIP = "relative flex min-h-9 items-center rounded-full text-sm font-semibold text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg aria-pressed:bg-orbe-field aria-pressed:text-orbe-fg";
/** A count sits on its button's corner, so the bar keeps its shape as it grows. */
const CORNER = "pointer-events-none absolute -right-1.5 -top-2";

/** The buttons of the bar's panels, each pressed while its panel shows, with what arrived while it did
 * not, and the one that turns the probe on and off. */
export function ChipRow({ tight = false, cards, shown, toggle, unread, probing, setProbing }: {
  /** The view is narrow, so the buttons stand closer to keep the bar one row. */
  tight?: boolean;
  cards: readonly CardId[];
  shown: ReadonlySet<CardId>;
  /** `keys` is true for a press by the keyboard. */
  toggle: (card: CardId, keys: boolean) => void;
  unread: Readonly<Partial<Record<CardId, number>>>;
  probing: boolean;
  setProbing: (on: boolean) => void;
}) {
  const chip = `${CHIP} ${tight ? "px-1.5" : "px-3"}`;
  return (
    <div aria-label="Panels" className="flex shrink-0 gap-0.5" data-testid="chips" role="group">
      {cards.map((card) => (
        <button aria-pressed={shown.has(card)} className={chip} data-testid={`chip-${card}`} key={card} onClick={(event) => toggle(card, event.detail === 0)} type="button">
          {CARDS[card].title}
          <span className={CORNER}>{shown.has(card) ? null : <Badge count={unread[card] ?? 0} />}</span>
        </button>
      ))}
      <button aria-pressed={probing} className={chip} data-testid="probe" onClick={() => setProbing(!probing)} title="Read a pin or a part (P)" type="button">
        Probes
      </button>
    </div>
  );
}

export interface ViewProps {
  readonly desk: Desk;
  readonly dispatch: (action: DeskAction) => void;
  /** The scene draws a printed part, such as a case, so More offers to draw it solid. */
  readonly printed: boolean;
  readonly seeThrough: boolean;
  readonly setSeeThrough: (on: boolean) => void;
  /** The current shows over the board. */
  readonly current: boolean;
  readonly setCurrent: (on: boolean) => void;
  /** Full screen, on a touch screen, or null for no button. */
  readonly full: Full | null;
}

/** One row of More: what it does, what arrived for it, the key that does it too, and a dot while it is on. */
function Row({ label, badge, hint, on, act, testid }: { label: string; badge?: ReactNode; hint?: string | false; on?: boolean; act: () => void; testid?: string }) {
  return (
    <button
      aria-pressed={on}
      className="flex min-h-10 w-full items-center gap-3 rounded-orbe px-3 text-left font-semibold hover:bg-orbe-field"
      data-testid={testid}
      onClick={act}
      type="button"
    >
      <span className="flex-1">{label}</span>
      {badge}
      {on === true ? <span className="size-2 shrink-0 rounded-full bg-orbe-accent" /> : null}
      {hint ? <kbd className="grid min-h-6 min-w-6 place-items-center rounded-md bg-orbe-field px-1.5 font-orbe text-xs font-semibold text-orbe-muted">{hint}</kbd> : null}
    </button>
  );
}

/** The controls the bar keeps out of the way. A choice, a press outside or Escape closes it. */
export function MoreMenu({
  view,
  live,
  cards = [],
  shown = new Set(),
  toggle = () => {},
  unread = {},
  touch,
  size,
}: {
  view: ViewProps;
  /** A running session, which the current and the cards need. */
  live: boolean;
  /** The cards that open and close from here. */
  cards?: readonly CardId[];
  shown?: ReadonlySet<CardId>;
  toggle?: (card: CardId) => void;
  unread?: Readonly<Partial<Record<CardId, number>>>;
  /** The last pointer was a finger, so no row names a key. */
  touch: boolean;
  /** The view's size, which the menu stays inside. */
  size: Size;
}) {
  const [open, setOpen] = useState(false);
  const cube = useCube();
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const close = () => {
    setOpen(false);
    button.current?.focus({ preventScroll: true });
  };
  useEffect(() => {
    if (!open) return;
    const away = (event: PointerEvent) => {
      if (event.target instanceof Node && box.current?.contains(event.target) !== true) setOpen(false);
    };
    // It runs before the viewer's own keys, so this Escape closes More and nothing else.
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      close();
    };
    window.addEventListener("pointerdown", away, { capture: true });
    window.addEventListener("keydown", onKey, { capture: true });
    return () => {
      window.removeEventListener("pointerdown", away, { capture: true });
      window.removeEventListener("keydown", onKey, { capture: true });
    };
  }, [open]);
  const { desk, dispatch, printed, seeThrough, setSeeThrough, current, setCurrent, full } = view;
  const then = (act: () => void) => () => {
    act();
    close();
  };
  const key = (name: string) => !touch && name;
  const waits = cards.reduce((sum, card) => sum + (unread[card] ?? 0), 0);
  return (
    <div className="ml-auto flex shrink-0" ref={box}>
      {full === null ? null : <FullButton className={TOOL} full={full} />}
      <button aria-expanded={open} aria-label="More" className={`${TOOL} relative`} data-testid="more" onClick={() => setOpen((was) => !was)} ref={button} title="More" type="button">
        <Ellipsis aria-hidden="true" className="size-5" />
        <span className={CORNER}>{open ? null : <Badge count={waits} />}</span>
      </button>
      {open ? (
        <div
          aria-label="More"
          className={`${PANEL} absolute overflow-y-auto rounded-orbe-bar p-1.5 text-sm`}
          data-testid="more-menu"
          role="group"
          style={menuPlace(size)}
        >
          {cards.map((card) => (
            <Row act={then(() => toggle(card))} badge={<Badge count={unread[card] ?? 0} />} key={card} label={CARDS[card].title} on={shown.has(card)} testid={`chip-${card}`} />
          ))}
          {live ? <Row act={then(() => setCurrent(!current))} hint={key("C")} label="Show the current" on={current} testid="current" /> : null}
          <Row act={then(() => showCube(!cube))} label="View cube" on={cube} testid="view-cube" />
          {printed ? <Row act={then(() => setSeeThrough(!seeThrough))} label="See through the case" on={seeThrough} testid="see-through" /> : null}
          {live ? <Row act={then(() => dispatch({ type: "sceneOnly", on: !desk.sceneOnly }))} hint={key("H")} label="Only the circuit" on={desk.sceneOnly} testid="scene-only" /> : null}
          <BackgroundChoice />
        </div>
      ) : null}
    </div>
  );
}
