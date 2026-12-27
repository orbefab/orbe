// The panels that float over the view, as one value a reducer changes. A panel is open or closed.
// The inputs stand over the bar, and every other panel on one of two rails, streams on the left and
// readings on the right. overlay.tsx says which of the open ones have room. The value is kept per
// surface, so the CLI page and the site each come back as they were left.

import type { Ref } from "./protocol";

export type CardId = "inputs" | "part" | "probes" | "serial" | "warnings" | "network" | "test";
export type Rail = "left" | "right";
/** The CLI page owns its window. The site's stage sits in a page that scrolls. */
export type Surface = "cli" | "site";

export interface CardInfo {
  readonly title: string;
  /** The rail it starts on, or null for the place over the bar, which it never leaves. */
  readonly rail: Rail | null;
  /** A stream of text, whose body keeps one height however much text has come. */
  readonly stream: boolean;
}

/** Every card. A new panel is one row here and one case in the card body's switch. */
export const CARDS: Readonly<Record<CardId, CardInfo>> = {
  inputs: { title: "Inputs", rail: null, stream: false },
  part: { title: "Part", rail: "right", stream: false },
  probes: { title: "Probes", rail: "right", stream: false },
  serial: { title: "Serial", rail: "left", stream: true },
  warnings: { title: "Warnings", rail: "left", stream: false },
  network: { title: "Network", rail: "left", stream: true },
  test: { title: "Last test", rail: "left", stream: false },
};

export const CARD_IDS = Object.keys(CARDS) as readonly CardId[];

/** The cards the bar has a button for, the inputs only when the circuit has some. On the site the bar also holds the
 * full screen button, and a phone has one row for all of it, so Probes is in More there. A click on a
 * part opens the Part card, and the word beside the project's name opens Last test. */
export const CHIPS: Readonly<Record<Surface, readonly CardId[]>> = { cli: ["inputs", "serial", "probes"], site: ["inputs", "serial"] };

/** What the circuit has given the cards since its scene opened. */
export interface Seen {
  /** A warning the scene does not accept, or a fault. */
  readonly warned: boolean;
  /** Any warning, the ones the scene accepts included. */
  readonly diagnosed: boolean;
  /** A board did something on the network. */
  readonly networked: boolean;
}

/** The cards More lists: one that holds something, and one that is up. A person on their own computer
 * also gets Warnings for the ones their scene accepts. */
export function tucked(desk: Desk, surface: Surface, seen: Seen): CardId[] {
  const holds = { warnings: seen.warned || (surface === "cli" && seen.diagnosed), network: seen.networked, probes: surface === "site" };
  return (["warnings", "network", "probes"] as const).filter((card) => !CHIPS[surface].includes(card) && (holds[card] || desk.open.includes(card)));
}

export interface Desk {
  /** The open cards, from the one opened longest ago to the latest. */
  readonly open: readonly CardId[];
  readonly rail: Readonly<Record<CardId, Rail | null>>;
  /** Every card in slot order. The right rail stacks its cards down from the top in this order,
   * and the left rail up from the bar. */
  readonly order: readonly CardId[];
  /** Serial opens by itself when the sketch first prints, until the person opens, moves or closes
   * it. */
  readonly serialWaits: boolean;
  /** Only the 3D view shows. The rest of the value is kept, so turning it off restores it. */
  readonly sceneOnly: boolean;
  /** The part the Part card reads, such as `@ldr`. */
  readonly selected: Ref | null;
}

export type DeskAction =
  /** Opens a card, and makes one that is open the latest. */
  | { readonly type: "open"; readonly card: CardId }
  | { readonly type: "close"; readonly card: CardId }
  /** Puts a card on `rail` before `before`, or last when that is null, and makes it the latest. */
  | { readonly type: "move"; readonly card: CardId; readonly rail: Rail; readonly before: CardId | null }
  /** Moves a card to the other rail. */
  | { readonly type: "swap"; readonly card: CardId }
  | { readonly type: "sceneOnly"; readonly on: boolean }
  /** The sketch printed. Opens Serial as the oldest card while it waits for that. */
  | { readonly type: "printed" }
  /** Selects a part and opens the Part card, or with null closes it. */
  | { readonly type: "select"; readonly part: Ref | null };

/** Every card closed. On the CLI page Serial waits for the sketch to print. */
export function defaultDesk(surface: Surface): Desk {
  return {
    open: [],
    rail: record((card) => CARDS[card].rail),
    order: CARD_IDS,
    serialWaits: surface === "cli",
    sceneOnly: false,
    selected: null,
  };
}

function record<T>(of: (card: CardId) => T): Record<CardId, T> {
  return Object.fromEntries(CARD_IDS.map((card) => [card, of(card)])) as Record<CardId, T>;
}

const isCard = (value: unknown): value is CardId => typeof value === "string" && value in CARDS;

/** The desk saved as `text`, or the surface's default for what is missing or not a desk. A Serial
 * card that opened by itself is closed again, since this sketch has printed nothing yet. */
export function readDesk(text: string | null, surface: Surface): Desk {
  const base = defaultDesk(surface);
  let saved: unknown;
  try {
    saved = JSON.parse(text ?? "null");
  } catch {
    return base;
  }
  if (typeof saved !== "object" || saved === null) return base;
  const value = saved as Record<string, unknown>;
  const field = (name: string) => (typeof value[name] === "object" && value[name] !== null ? value[name] : {}) as Record<string, unknown>;
  const cards = (list: unknown) => unique((Array.isArray(list) ? list : []).filter(isCard));
  const selected = typeof value.selected === "string" && value.selected.startsWith("@") ? (value.selected as Ref) : null;
  const serialWaits = value.serialWaits === true;
  // A desk may name its open cards by a state for each, where a card folded to its title is closed.
  const was = Array.isArray(value.open) ? value.open : [...cards(value.raised).filter((card) => field("cards")[card] === "open"), ...(value.inputs === true ? ["inputs"] : [])];
  const order = cards(value.order);
  return {
    open: cards(was).filter((card) => !(card === "part" && selected === null) && !(card === "serial" && serialWaits)),
    rail: record((card) => {
      const rail = field("rail")[card];
      return base.rail[card] !== null && (rail === "left" || rail === "right") ? rail : base.rail[card];
    }),
    order: [...order, ...CARD_IDS.filter((card) => !order.includes(card))],
    serialWaits,
    sceneOnly: value.sceneOnly === true,
    selected,
  };
}

const unique = <T>(list: readonly T[]): T[] => [...new Set(list)];

/** `desk` with no `card`, as a scene that gives the card nothing shows it. */
export const without = (desk: Desk, card: CardId): Desk => (desk.open.includes(card) ? { ...desk, open: desk.open.filter((each) => each !== card) } : desk);

const opened = (desk: Desk, card: CardId): Desk => ({ ...desk, open: [...without(desk, card).open, card] });

export function deskReducer(desk: Desk, action: DeskAction): Desk {
  const next = reduced(desk, action);
  // Any action on the Serial card is the person's own, which it keeps from then on.
  return "card" in action && action.card === "serial" ? { ...next, serialWaits: false } : next;
}

function reduced(desk: Desk, action: DeskAction): Desk {
  switch (action.type) {
    case "open":
      return opened(desk, action.card);
    case "close":
      return { ...without(desk, action.card), selected: action.card === "part" ? null : desk.selected };
    case "move": {
      const rest = desk.order.filter((each) => each !== action.card);
      const at = action.before === null ? rest.length : rest.indexOf(action.before);
      const order = at < 0 ? [...rest, action.card] : [...rest.slice(0, at), action.card, ...rest.slice(at)];
      return opened({ ...desk, rail: { ...desk.rail, [action.card]: action.rail }, order }, action.card);
    }
    case "swap":
      return opened({ ...desk, rail: { ...desk.rail, [action.card]: desk.rail[action.card] === "left" ? "right" : "left" } }, action.card);
    case "sceneOnly":
      return desk.sceneOnly === action.on ? desk : { ...desk, sceneOnly: action.on };
    case "printed":
      return desk.serialWaits && !desk.open.includes("serial") ? { ...desk, open: ["serial", ...desk.open] } : desk;
    case "select":
      if (action.part === null) return desk.selected === null ? desk : { ...without(desk, "part"), selected: null };
      return opened({ ...desk, selected: action.part }, "part");
  }
}

/** The cards of `shown` on `rail`, in slot order. */
export const railCards = (desk: Desk, rail: Rail, shown: ReadonlySet<CardId>): CardId[] => desk.order.filter((card) => desk.rail[card] === rail && shown.has(card));
