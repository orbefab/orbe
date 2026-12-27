// The cards that float over the view, as one value a reducer changes. Each card sits on one of
// two rails, streams on the left and readings on the right, and a rail short of room folds the
// cards raised longest ago. A phone shows one card, the latest raised. The value is kept per
// surface, so the CLI page and the site each come back as they were left.

import type { Ref } from "./protocol";

export type CardId = "part" | "probes" | "serial" | "warnings" | "network" | "test";
export type Rail = "left" | "right";
/** A folded card shows only its title bar. */
export type CardState = "closed" | "open" | "folded";
/** The CLI page owns its window. The site's stage sits in a page that scrolls. */
export type Surface = "cli" | "site";

export interface CardInfo {
  readonly title: string;
  /** The rail it starts on. */
  readonly rail: Rail;
  /** A stream of text, whose body keeps one height however much text has come. */
  readonly stream: boolean;
}

/** Every card. A new panel is one row here and one case in the card body's switch. */
export const CARDS: Readonly<Record<CardId, CardInfo>> = {
  part: { title: "Part", rail: "right", stream: false },
  probes: { title: "Probes", rail: "right", stream: false },
  serial: { title: "Serial", rail: "left", stream: true },
  warnings: { title: "Warnings", rail: "left", stream: false },
  network: { title: "Network", rail: "left", stream: true },
  test: { title: "Last test", rail: "left", stream: false },
};

export const CARD_IDS = Object.keys(CARDS) as readonly CardId[];

/** The cards the bar has a chip for, whatever the circuit does. On the site the bar also holds the
 * full screen button, and a phone has one row for all of it, so Probes is in More there. A click on a
 * part opens the Part card, and the word beside the project's name opens Last test. */
export const CHIPS: Readonly<Record<Surface, readonly CardId[]>> = { cli: ["serial", "probes"], site: ["serial"] };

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
  return (["warnings", "network", "probes"] as const).filter((card) => !CHIPS[surface].includes(card) && (holds[card] || desk.cards[card] !== "closed"));
}

export interface Desk {
  readonly cards: Readonly<Record<CardId, CardState>>;
  readonly rail: Readonly<Record<CardId, Rail>>;
  /** Every card in slot order. The right rail stacks its cards down from the top in this order,
   * and the left rail up from the bar. */
  readonly order: readonly CardId[];
  /** The cards that are not closed, from the one raised longest ago to the latest. */
  readonly raised: readonly CardId[];
  /** The camera's own buttons show. */
  readonly pad: boolean;
  /** The list of inputs shows over the bar. */
  readonly inputs: boolean;
  /** Serial opens by itself when the sketch first prints, until the person opens, folds, moves or
   * closes it. */
  readonly serialWaits: boolean;
  /** Only the 3D view shows. The rest of the value is kept, so turning it off restores it. */
  readonly sceneOnly: boolean;
  /** The part the Part card reads, such as `@ldr`. */
  readonly selected: Ref | null;
}

export type DeskAction =
  /** Opens a card, or keeps it folded, and makes it the latest raised. */
  | { readonly type: "raise"; readonly card: CardId }
  | { readonly type: "close"; readonly card: CardId }
  /** A chip, or the word beside the project's name: closes its card when it is pressed, as {@link pressed} says, else opens and raises
   * it. `folds` are the cards the stage folds to their titles for room. */
  | { readonly type: "chip"; readonly card: CardId; readonly phone: boolean; readonly folds?: ReadonlySet<CardId> }
  /** A card's title: folds an open card, and opens and raises a folded one. */
  | { readonly type: "fold"; readonly card: CardId }
  /** Puts a card on `rail` before `before`, or last when that is null, and raises it. */
  | { readonly type: "move"; readonly card: CardId; readonly rail: Rail; readonly before: CardId | null }
  /** Moves a card to the other rail. */
  | { readonly type: "swap"; readonly card: CardId }
  | { readonly type: "pad"; readonly open: boolean }
  | { readonly type: "inputs"; readonly open: boolean }
  | { readonly type: "sceneOnly"; readonly on: boolean }
  /** The sketch printed. Opens Serial under the cards already raised while it waits for that. */
  | { readonly type: "printed" }
  /** Selects a part and raises the Part card, or with null closes it. */
  | { readonly type: "select"; readonly part: Ref | null };

/** Every card and the list of inputs closed and the pad folded. On the CLI page Serial waits for the sketch to print. */
export function defaultDesk(surface: Surface): Desk {
  return {
    cards: record(() => "closed"),
    rail: record((card) => CARDS[card].rail),
    order: CARD_IDS,
    raised: [],
    pad: false,
    inputs: false,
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
  const field = <T>(name: string, ok: (each: unknown) => each is T, fallback: (card: CardId) => T) => {
    const from = (typeof value[name] === "object" && value[name] !== null ? value[name] : {}) as Record<string, unknown>;
    return record((card) => {
      const each = from[card];
      return ok(each) ? each : fallback(card);
    });
  };
  const isState = (each: unknown): each is CardState => each === "closed" || each === "open" || each === "folded";
  const isRail = (each: unknown): each is Rail => each === "left" || each === "right";
  const selected = typeof value.selected === "string" && value.selected.startsWith("@") ? (value.selected as Ref) : null;
  const cards = field("cards", isState, (card) => base.cards[card]);
  if (selected === null) cards.part = "closed";
  const serialWaits = value.serialWaits === true;
  if (serialWaits) cards.serial = "closed";
  const order = unique((Array.isArray(value.order) ? value.order : []).filter(isCard));
  const raised = unique((Array.isArray(value.raised) ? value.raised : []).filter(isCard)).filter((card) => cards[card] !== "closed");
  return {
    cards,
    rail: field("rail", isRail, (card) => base.rail[card]),
    order: [...order, ...CARD_IDS.filter((card) => !order.includes(card))],
    // A card that is open but was never raised counts as raised longest ago.
    raised: [...CARD_IDS.filter((card) => cards[card] !== "closed" && !raised.includes(card)), ...raised],
    pad: value.pad === true,
    inputs: value.inputs === true,
    serialWaits,
    sceneOnly: value.sceneOnly === true,
    selected,
  };
}

const unique = <T>(list: readonly T[]): T[] => [...new Set(list)];

const withCard = (desk: Desk, card: CardId, state: CardState): Desk => ({
  ...desk,
  cards: { ...desk.cards, [card]: state },
  raised: state === "closed" ? desk.raised.filter((each) => each !== card) : desk.raised,
});

const raise = (desk: Desk, card: CardId): Desk => ({
  ...desk,
  cards: { ...desk.cards, [card]: desk.cards[card] === "folded" ? "folded" : "open" },
  raised: [...desk.raised.filter((each) => each !== card), card],
});

export function deskReducer(desk: Desk, action: DeskAction): Desk {
  const next = reduced(desk, action);
  // Any action on the Serial card is the person's own, which it keeps from then on.
  return "card" in action && action.card === "serial" ? { ...next, serialWaits: false } : next;
}

function reduced(desk: Desk, action: DeskAction): Desk {
  switch (action.type) {
    case "raise":
      return raise(desk, action.card);
    case "close":
      return action.card === "part" ? { ...withCard(desk, "part", "closed"), selected: null } : withCard(desk, action.card, "closed");
    case "chip":
      return pressed(desk, action.card, action.phone, action.folds) ? withCard(desk, action.card, "closed") : raise(withCard(desk, action.card, "open"), action.card);
    case "fold":
      return desk.cards[action.card] === "open" ? withCard(desk, action.card, "folded") : raise(withCard(desk, action.card, "open"), action.card);
    case "move": {
      const rest = desk.order.filter((each) => each !== action.card);
      const at = action.before === null ? rest.length : rest.indexOf(action.before);
      const order = at < 0 ? [...rest, action.card] : [...rest.slice(0, at), action.card, ...rest.slice(at)];
      return raise({ ...desk, rail: { ...desk.rail, [action.card]: action.rail }, order }, action.card);
    }
    case "swap":
      return raise({ ...desk, rail: { ...desk.rail, [action.card]: desk.rail[action.card] === "left" ? "right" : "left" } }, action.card);
    case "pad":
      return desk.pad === action.open ? desk : { ...desk, pad: action.open };
    case "inputs":
      return { ...desk, inputs: action.open };
    case "sceneOnly":
      return desk.sceneOnly === action.on ? desk : { ...desk, sceneOnly: action.on };
    case "printed":
      if (!desk.serialWaits || desk.cards.serial !== "closed") return desk;
      return { ...withCard(desk, "serial", "open"), raised: ["serial", ...desk.raised] };
    case "select":
      if (action.part === null) return desk.selected === null ? desk : { ...withCard(desk, "part", "closed"), selected: null };
      return raise({ ...desk, selected: action.part }, "part");
  }
}

/** The cards on `rail` that are not closed, in slot order. */
export function railCards(desk: Desk, rail: Rail): CardId[] {
  return desk.order.filter((card) => desk.rail[card] === rail && desk.cards[card] !== "closed");
}

/** A card's least height while open, in CSS px. Below this a rail folds a card. */
export const CARD_MIN_PX = 190;
/** A folded card's title bar and the gap under it, in CSS px. */
export const TITLE_PX = 48;
export const GAP_PX = 8;

/** The open cards a rail `height` px tall folds for room: those raised longest ago, until the
 * rest fit at {@link CARD_MIN_PX} each beside the folded titles. The latest raised always stays
 * open. */
export function squeezed(desk: Desk, rail: Rail, height: number): ReadonlySet<CardId> {
  const cards = railCards(desk, rail);
  const open = cards.filter((card) => desk.cards[card] === "open");
  const latestFirst = [...open].sort((a, b) => desk.raised.lastIndexOf(b) - desk.raised.lastIndexOf(a));
  let keep = latestFirst.length;
  while (keep > 1 && keep * (CARD_MIN_PX + GAP_PX) + (cards.length - keep) * TITLE_PX > height + GAP_PX) keep -= 1;
  return new Set(latestFirst.slice(keep));
}

/** The open cards a narrow stage folds so the board has room: when the room between the rails,
 * `between` px, is narrower than a rail, `rail` px, and both rails hold an open card, every open
 * card on the rail whose latest raised card is older folds to its title. A folded rail is short,
 * so the board takes the room above or below it, and a tap on a title brings that rail back and
 * folds the other. */
export function crowded(desk: Desk, between: number, rail: number): ReadonlySet<CardId> {
  if (between >= rail) return new Set();
  const open = (side: Rail) => railCards(desk, side).filter((card) => desk.cards[card] === "open");
  const left = open("left");
  const right = open("right");
  if (left.length === 0 || right.length === 0) return new Set();
  const latest = (cards: readonly CardId[]) => Math.max(...cards.map((card) => desk.raised.lastIndexOf(card)));
  return new Set(latest(left) > latest(right) ? right : left);
}

/** `desk` with no `card`, as a scene that gives the card nothing shows it. */
export const without = (desk: Desk, card: CardId): Desk => (desk.cards[card] === "closed" ? desk : withCard(desk, card, "closed"));

/** The one card a phone shows: the latest raised that is not closed. */
export function phoneCard(desk: Desk): CardId | null {
  for (let k = desk.raised.length - 1; k >= 0; k -= 1) {
    const card = desk.raised[k] as CardId;
    if (desk.cards[card] !== "closed") return card;
  }
  return null;
}

/** Whether `card` is up: not closed, and on a phone the one card shown. */
export function shows(desk: Desk, card: CardId, phone: boolean): boolean {
  return desk.cards[card] !== "closed" && (!phone || phoneCard(desk) === card);
}

/** What a press on a card's title does. A card the stage has folded for room stays open in the
 * desk, so the press raises it and its rail comes back. Any other press folds. */
export function titleAction(stageFolded: boolean): "raise" | "fold" {
  return stageFolded ? "raise" : "fold";
}

/** Whether `card`'s chip reads pressed: the card is up and open, folded to its title neither by
 * its own title nor by the stage, whose `folds` are the cards {@link squeezed} and
 * {@link crowded} fold for room. A chip that is not pressed opens and raises its card. */
export function pressed(desk: Desk, card: CardId, phone: boolean, folds: ReadonlySet<CardId> = new Set()): boolean {
  return shows(desk, card, phone) && desk.cards[card] === "open" && !folds.has(card);
}
