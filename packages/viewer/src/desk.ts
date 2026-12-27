// The panels that float over the view, as one value a reducer changes. The inputs have a place over
// the bar, and every other panel shares one place beside them, on the left or the right. The value is
// kept per surface, so the CLI page and the site each come back as they were left.

import type { Ref } from "./protocol";

export type CardId = "inputs" | "part" | "serial" | "network" | "test";
export type Side = "left" | "right";
/** The CLI page owns its window. The site's stage sits in a page that scrolls. */
export type Surface = "cli" | "site";

export interface CardInfo {
  readonly title: string;
  /** A stream of text, whose body keeps one height however much text has come. */
  readonly stream: boolean;
}

/** Every card. A new panel is one row here and one case in the card body's switch. */
export const CARDS: Readonly<Record<CardId, CardInfo>> = {
  inputs: { title: "Inputs", stream: false },
  part: { title: "Part", stream: false },
  serial: { title: "Serial", stream: true },
  network: { title: "Network", stream: true },
  test: { title: "Last test", stream: false },
};

export interface Desk {
  /** The open cards: the inputs, and at most one other. */
  readonly open: readonly CardId[];
  /** Where the other card stands on a view wide enough for two sides. */
  readonly side: Side;
  /** Only the 3D view shows. The rest of the value is kept, so turning it off restores it. */
  readonly sceneOnly: boolean;
  /** The part the Part card reads, such as `@ldr`, while that card is open. */
  readonly selected: Ref | null;
}

export type DeskAction =
  /** Opens a card. One that is not the inputs takes the place of the other that is open. */
  | { readonly type: "open"; readonly card: CardId }
  | { readonly type: "close"; readonly card: CardId }
  | { readonly type: "side"; readonly side: Side }
  | { readonly type: "sceneOnly"; readonly on: boolean }
  /** Selects a part and opens the Part card, or with null closes it. */
  | { readonly type: "select"; readonly part: Ref | null };

export const EMPTY_DESK: Desk = { open: [], side: "left", sceneOnly: false, selected: null };

const isCard = (value: unknown): value is CardId => typeof value === "string" && value in CARDS;

/** The desk saved as `text`, with the default for what is missing or not a desk. */
export function readDesk(text: string | null): Desk {
  let saved: unknown;
  try {
    saved = JSON.parse(text ?? "null");
  } catch {
    return EMPTY_DESK;
  }
  if (typeof saved !== "object" || saved === null) return EMPTY_DESK;
  const { open, cards, raised, inputs, side, sceneOnly, selected } = saved as Record<string, unknown>;
  // A desk may name its open cards by a state for each, where a card folded to its title is closed.
  const states = (cards ?? {}) as Record<string, unknown>;
  const was: unknown[] = Array.isArray(open) ? open : [...(Array.isArray(raised) ? raised : []).filter((card) => states[card] === "open"), ...(inputs === true ? ["inputs"] : [])];
  const part = typeof selected === "string" && selected.startsWith("@") ? (selected as Ref) : null;
  const start: Desk = { ...EMPTY_DESK, side: side === "right" ? "right" : "left", sceneOnly: sceneOnly === true };
  return was.filter(isCard).reduce((desk, card) => (card !== "part" ? opened(desk, card) : part === null ? desk : { ...opened(desk, card), selected: part }), start);
}

/** `desk` with `card` closed. */
export const without = (desk: Desk, card: CardId): Desk =>
  desk.open.includes(card) ? { ...desk, open: desk.open.filter((each) => each !== card), selected: card === "part" ? null : desk.selected } : desk;

function opened(desk: Desk, card: CardId): Desk {
  const stays = desk.open.filter((each) => each !== card && (card === "inputs" || each === "inputs"));
  return { ...desk, open: [...stays, card], selected: card === "inputs" ? desk.selected : null };
}

export function deskReducer(desk: Desk, action: DeskAction): Desk {
  switch (action.type) {
    case "open":
      return opened(desk, action.card);
    case "close":
      return without(desk, action.card);
    case "side":
      return { ...desk, side: action.side };
    case "sceneOnly":
      return { ...desk, sceneOnly: action.on };
    case "select":
      return action.part === null ? without(desk, "part") : { ...opened(desk, "part"), selected: action.part };
  }
}
