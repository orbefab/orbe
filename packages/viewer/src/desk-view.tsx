// What the bar holds beside Play: the chips that open cards, the way below the table, and More.

import { Ellipsis, House } from "lucide-react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { BackgroundChoice } from "./background-choice";
import type { CameraPad } from "./camera-rig";
import { Badge } from "./cards";
import { type CardId, CARDS, type Desk, type DeskAction, pressed } from "./desk";
import { HandChoice } from "./hand-choice";
import { menuPlace, type Size } from "./overlay";
import { PANEL } from "./play-bar";

/** The bar over the view's lower edge. What does not fit its width goes on a second row, so
 * nothing in it is ever cut or scrolled out of sight. `full` spans the view. */
export function Bar({ full = false, tray, children }: { full?: boolean; tray?: string; children: ReactNode }) {
  return (
    <div className={`${PANEL} relative flex max-w-full flex-wrap items-center gap-1.5 rounded-orbe-bar p-1.5 ${full ? "w-full" : (tray ?? "w-fit")}`} data-testid="bar">
      {children}
    </div>
  );
}

/** The line between two groups of the bar. */
export const Rule = () => <span aria-hidden="true" className="h-6 w-px shrink-0 bg-orbe-line" />;

const ICON = "size-[1.125rem]";
const TOOL = "grid size-9 shrink-0 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg aria-expanded:bg-orbe-field aria-expanded:text-orbe-fg";

/** One chip per card in `cards`, pressed while its card shows open, with what arrived while it was
 * out of sight. `folds` are the cards the stage folds to their titles. */
export function ChipRow({
  cards,
  desk,
  dispatch,
  phone,
  folds,
  unread,
}: {
  cards: readonly CardId[];
  desk: Desk;
  dispatch: (action: DeskAction) => void;
  phone: boolean;
  folds: ReadonlySet<CardId>;
  unread: Readonly<Partial<Record<CardId, number>>>;
}) {
  return (
    <div aria-label="Panels" className={phone ? "contents" : "flex min-w-0 flex-wrap gap-0.5"} data-testid="chips" role="group">
      {cards.map((card) => {
        const on = pressed(desk, card, phone, folds);
        return (
          <button
            aria-pressed={on}
            className="flex min-h-9 items-center rounded-full px-3 text-sm font-semibold text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg aria-pressed:bg-orbe-field aria-pressed:text-orbe-fg"
            data-testid={`chip-${card}`}
            key={card}
            onClick={() => dispatch({ type: "chip", card, phone, folds })}
            type="button"
          >
            {CARDS[card].title}
            {on ? null : <Badge count={unread[card] ?? 0} warn={card === "warnings"} />}
          </button>
        );
      })}
    </div>
  );
}

export interface ViewProps {
  readonly pad: CameraPad;
  readonly desk: Desk;
  readonly dispatch: (action: DeskAction) => void;
  /** The scene draws a printed part, such as a case, so More offers to draw it solid. */
  readonly printed: boolean;
  readonly seeThrough: boolean;
  readonly setSeeThrough: (on: boolean) => void;
  /** The build has a soldered side, so the view may go below the table. */
  readonly passable: boolean;
  /** A hand goes over one of the sensors, so More offers its styles. */
  readonly hand: boolean;
  readonly below: boolean;
  readonly setBelow: (on: boolean) => void;
}

/** Below the table for a build with a soldered side, and a button that frames the circuit. */
export function ViewTools({ pad, passable, below, setBelow }: ViewProps) {
  return (
    <div aria-label="View" className="flex shrink-0 items-center gap-0.5 text-sm" data-testid="view-bar" role="group">
      {passable ? (
        <button aria-pressed={below} className="min-h-9 rounded-full px-3 font-semibold text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg aria-pressed:bg-orbe-field aria-pressed:text-orbe-fg" data-testid="below" onClick={() => setBelow(!below)} title="From below the table (U)" type="button">
          Below
        </button>
      ) : null}
      <button aria-label="Frame the circuit (F)" className={TOOL} onClick={() => pad.reframe()} title="Frame the circuit (F)" type="button">
        <House aria-hidden="true" className={ICON} />
      </button>
    </div>
  );
}

/** One row of More: what it does, the key that does it too, and a dot while it is on. */
function Row({ label, hint, on, act, testid }: { label: string; hint?: string | false; on?: boolean; act: () => void; testid?: string }) {
  return (
    <button
      aria-pressed={on}
      className="flex min-h-10 w-full items-center gap-3 rounded-orbe px-3 text-left font-semibold hover:bg-orbe-field"
      data-testid={testid}
      onClick={act}
      type="button"
    >
      <span className="flex-1">{label}</span>
      {on === true ? <span className="size-2 shrink-0 rounded-full bg-orbe-accent" /> : null}
      {hint ? <kbd className="grid min-h-6 min-w-6 place-items-center rounded-md bg-orbe-field px-1.5 font-orbe text-xs font-semibold text-orbe-muted">{hint}</kbd> : null}
    </button>
  );
}

/** The controls the bar keeps out of the way. A choice, a press outside or Escape closes it. */
export function MoreMenu({
  view,
  tools,
  live,
  touch,
  probing,
  setProbing,
  size,
}: {
  view: ViewProps;
  /** The bar has no room for {@link ViewTools}, so its two are here. */
  tools: boolean;
  /** A running session, which a probe and the cards need. */
  live: boolean;
  /** The last pointer was a finger, so no row names a key. */
  touch: boolean;
  probing: boolean;
  setProbing: (on: boolean) => void;
  /** The view's size, which the menu stays inside. */
  size: Size;
}) {
  const [open, setOpen] = useState(false);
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
  const { pad, desk, dispatch, printed, seeThrough, setSeeThrough, passable, hand, below, setBelow } = view;
  const then = (act: () => void) => () => {
    act();
    close();
  };
  const key = (name: string) => !touch && name;
  return (
    <div className="ml-auto shrink-0" ref={box}>
      <button aria-expanded={open} aria-label="More" className={TOOL} data-testid="more" onClick={() => setOpen((was) => !was)} ref={button} title="More" type="button">
        <Ellipsis aria-hidden="true" className="size-5" />
      </button>
      {open ? (
        <div
          aria-label="More"
          className={`${PANEL} absolute overflow-y-auto rounded-orbe-bar p-1.5 text-sm`}
          data-testid="more-menu"
          role="group"
          style={menuPlace(size)}
        >
          {tools ? <Row act={then(() => pad.reframe())} hint={key("F")} label="Frame the circuit" /> : null}
          {tools && passable ? <Row act={then(() => setBelow(!below))} hint={key("U")} label={below ? "Back above the table" : "Look from below"} testid="below" /> : null}
          {live ? <Row act={then(() => setProbing(!probing))} hint={key("P")} label="Probe a pin" on={probing} testid="probe" /> : null}
          {printed ? <Row act={then(() => setSeeThrough(!seeThrough))} label="See through the case" on={seeThrough} testid="see-through" /> : null}
          {live ? <Row act={then(() => dispatch({ type: "sceneOnly", on: !desk.sceneOnly }))} hint={key("H")} label="Only the circuit" on={desk.sceneOnly} testid="scene-only" /> : null}
          <BackgroundChoice />
          {hand ? <HandChoice /> : null}
        </div>
      ) : null}
    </div>
  );
}
