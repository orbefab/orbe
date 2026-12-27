// What the bar holds beside Play: the chips that open the inputs and the cards, and More.

import { Ellipsis, House } from "lucide-react";
import { type ReactNode, type Ref, useEffect, useRef, useState } from "react";
import { BackgroundChoice } from "./background-choice";
import type { CameraPad } from "./camera-rig";
import { Badge } from "./cards";
import { type CardId, CARDS, CHIPS, type Desk, type DeskAction, pressed, shows } from "./desk";
import { menuPlace, type Size } from "./overlay";
import { PANEL } from "./play-bar";

/** The bar over the view's lower edge, one row at every width. `full` spans the view. */
export function Bar({ full = false, children }: { full?: boolean; children: ReactNode }) {
  return (
    <div className={`${PANEL} relative flex max-w-full items-center gap-1 rounded-orbe-bar p-1.5 ${full ? "w-full" : "w-fit"}`} data-testid="bar">
      {children}
    </div>
  );
}

const ICON = "size-[1.125rem]";
const TOOL = "grid size-9 shrink-0 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg aria-expanded:bg-orbe-field aria-expanded:text-orbe-fg";

const CHIP = "relative flex min-h-9 shrink-0 items-center rounded-full px-3 text-sm font-semibold text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg aria-pressed:bg-orbe-field aria-pressed:text-orbe-fg aria-expanded:bg-orbe-field aria-expanded:text-orbe-fg max-[374px]:px-2.5 max-[340px]:px-1.5";

/** Opens the list of inputs over the bar, and closes it. */
export function InputsChip({ open, set, nodeRef }: { open: boolean; set: (open: boolean, keys: boolean) => void; nodeRef: Ref<HTMLButtonElement> }) {
  return (
    <button aria-expanded={open} className={CHIP} data-testid="chip-inputs" onClick={(event) => set(!open, event.detail === 0)} ref={nodeRef} type="button">
      Inputs
    </button>
  );
}

/** One chip per card of {@link CHIPS}, pressed while its card shows open, with what arrived while it
 * was out of sight. `folds` are the cards the stage folds to their titles. */
export function ChipRow({
  desk,
  dispatch,
  phone,
  folds,
  unread,
}: {
  desk: Desk;
  dispatch: (action: DeskAction) => void;
  phone: boolean;
  folds: ReadonlySet<CardId>;
  unread: Readonly<Partial<Record<CardId, number>>>;
}) {
  return (
    <div aria-label="Panels" className="contents" data-testid="chips" role="group">
      {CHIPS.map((card) => {
        const on = pressed(desk, card, phone, folds);
        return (
          <button
            aria-pressed={on}
            className={CHIP}
            data-testid={`chip-${card}`}
            key={card}
            onClick={() => dispatch({ type: "chip", card, phone, folds })}
            type="button"
          >
            {CARDS[card].title}
            {/* Over the corner, so the bar stays as it is while the count grows. */}
            <span className="pointer-events-none absolute -top-2 right-0 translate-x-2/5">{on ? null : <Badge count={unread[card] ?? 0} />}</span>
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
  readonly below: boolean;
  readonly setBelow: (on: boolean) => void;
}

/** What the bar holds where nothing runs: below the table for a build with a soldered side, and a
 * button that frames the circuit. */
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
function Row({ label, hint, count = 0, on, act, testid }: { label: string; hint?: string | false; /** What arrived unread. */ count?: number; on?: boolean; act: () => void; testid?: string }) {
  return (
    <button
      aria-pressed={on}
      className="flex min-h-10 w-full items-center gap-3 rounded-orbe px-3 text-left font-semibold hover:bg-orbe-field"
      data-testid={testid}
      onClick={act}
      type="button"
    >
      <span className="flex-1">{label}</span>
      <Badge count={count} warn={label === CARDS.warnings.title} />
      {on === true ? <span className="size-2 shrink-0 rounded-full bg-orbe-accent" /> : null}
      {hint ? <kbd className="grid min-h-6 min-w-6 place-items-center rounded-md bg-orbe-field px-1.5 font-orbe text-xs font-semibold text-orbe-muted">{hint}</kbd> : null}
    </button>
  );
}

/** The controls the bar keeps out of the way. A choice, a press outside or Escape closes it. */
export function MoreMenu({
  view,
  live,
  phone = false,
  cards = [],
  unread = {},
  touch,
  probing,
  setProbing,
  size,
}: {
  view: ViewProps;
  /** A running session, which a probe and the cards need. */
  live: boolean;
  phone?: boolean;
  /** The cards that open from here. */
  cards?: readonly CardId[];
  unread?: Readonly<Partial<Record<CardId, number>>>;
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
  const { pad, desk, dispatch, printed, seeThrough, setSeeThrough, passable, below, setBelow } = view;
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
          {cards.map((card) => (
            <Row act={then(() => dispatch({ type: "chip", card, phone }))} count={unread[card]} key={card} label={CARDS[card].title} on={shows(desk, card, phone)} testid={`chip-${card}`} />
          ))}
          {live ? <Row act={then(() => pad.reframe())} hint={key("F")} label="Frame the circuit" /> : null}
          {live && passable ? <Row act={then(() => setBelow(!below))} hint={key("U")} label={below ? "Back above the table" : "Look from below"} testid="below" /> : null}
          {live ? <Row act={then(() => setProbing(!probing))} hint={key("P")} label="Probe a pin" on={probing} testid="probe" /> : null}
          {printed ? <Row act={then(() => setSeeThrough(!seeThrough))} label="See through the case" on={seeThrough} testid="see-through" /> : null}
          {live ? <Row act={then(() => dispatch({ type: "sceneOnly", on: !desk.sceneOnly }))} hint={key("H")} label="Only the circuit" on={desk.sceneOnly} testid="scene-only" /> : null}
          <BackgroundChoice />
        </div>
      ) : null}
    </div>
  );
}
