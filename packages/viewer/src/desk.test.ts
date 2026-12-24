import { describe, expect, test } from "vitest";
import { CARD_MIN_PX, type CardId, chips, crowded, defaultDesk, type Desk, type DeskAction, deskReducer, GAP_PX, phoneCard, pressed, railCards, readDesk, type Seen, shows, squeezed, type Surface, TITLE_PX, titleAction, without } from "./desk";

const run = (desk: Desk, ...actions: DeskAction[]) => actions.reduce(deskReducer, desk);
const openCards = (desk: Desk) => Object.entries(desk.cards).filter(([, state]) => state !== "closed").map(([card]) => card);

test("each surface starts with every card closed and the pad folded", () => {
  for (const surface of ["cli", "site"] as const) {
    expect(openCards(defaultDesk(surface))).toEqual([]);
    expect(defaultDesk(surface).pad).toBe(false);
  }
});

test("on the CLI page Serial opens when the sketch first prints, and stays as the person then leaves it", () => {
  const printed = run(defaultDesk("cli"), { type: "printed" });
  expect(openCards(printed)).toEqual(["serial"]);
  const closed = run(printed, { type: "close", card: "serial" });
  expect(openCards(run(closed, { type: "printed" }))).toEqual([]);
  expect(openCards(run(readDesk(JSON.stringify(closed), "cli"), { type: "printed" }))).toEqual([]);
  // The site's stage opens nothing by itself.
  expect(openCards(run(defaultDesk("site"), { type: "printed" }))).toEqual([]);
});

test("a Serial that opened by itself waits for the next sketch to print, and one a person opened stays open", () => {
  const byItself = readDesk(JSON.stringify(run(defaultDesk("cli"), { type: "printed" })), "cli");
  expect(openCards(byItself)).toEqual([]);
  expect(openCards(run(byItself, { type: "printed" }))).toEqual(["serial"]);
  const byHand = run(defaultDesk("cli"), { type: "chip", card: "serial", phone: false });
  expect(openCards(readDesk(JSON.stringify(byHand), "cli"))).toEqual(["serial"]);
});

test("Serial opening by itself on a phone does not cover the card a person has up", () => {
  const desk = run(defaultDesk("cli"), { type: "select", part: "@ldr" }, { type: "printed" });
  expect(phoneCard(desk)).toBe("part");
});

test("a scene with nothing to set shows no Inputs card, and the saved desk keeps it", () => {
  const desk = run(defaultDesk("cli"), { type: "raise", card: "inputs" }, { type: "raise", card: "probes" });
  expect(openCards(without(desk, "inputs"))).toEqual(["probes"]);
  expect(phoneCard(run(without(desk, "inputs"), { type: "close", card: "probes" }))).toBeNull();
  expect(openCards(desk)).toEqual(["probes", "inputs"]);
});

test("a chip opens its card, and again closes it", () => {
  const opened = run(defaultDesk("site"), { type: "chip", card: "inputs", phone: false });
  expect(opened.cards.inputs).toBe("open");
  expect(railCards(opened, "right")).toEqual(["inputs"]);
  expect(run(opened, { type: "chip", card: "inputs", phone: false }).cards.inputs).toBe("closed");
});

test("on a phone a chip raises an open card that is not up, and only the card up shows", () => {
  const two = run(defaultDesk("site"), { type: "chip", card: "inputs", phone: true }, { type: "chip", card: "serial", phone: true });
  expect(phoneCard(two)).toBe("serial");
  expect([shows(two, "inputs", true), shows(two, "inputs", false)]).toEqual([false, true]);
  const back = run(two, { type: "chip", card: "inputs", phone: true });
  expect(back.cards.inputs).toBe("open");
  expect(phoneCard(back)).toBe("inputs");
  // Closing the card up shows the one raised before it.
  expect(phoneCard(run(back, { type: "chip", card: "inputs", phone: true }))).toBe("serial");
});

test("a full rail folds the cards raised longest ago, and raising a folded one folds the next oldest", () => {
  const desk = run(
    defaultDesk("site"),
    { type: "raise", card: "serial" },
    { type: "raise", card: "warnings" },
    { type: "raise", card: "network" },
  );
  const two = 2 * (CARD_MIN_PX + GAP_PX) + TITLE_PX;
  expect([...squeezed(desk, "left", two)].sort()).toEqual(["serial"]);
  expect([...squeezed(run(desk, { type: "raise", card: "serial" }), "left", two)].sort()).toEqual(["warnings"]);
  expect(squeezed(desk, "left", 4000).size).toBe(0);
  // However short, the latest raised stays open.
  expect([...squeezed(desk, "left", 10)].sort()).toEqual(["serial", "warnings"]);
});

test("a click on a part selects it and raises the Part card, and closing the card drops the selection", () => {
  const picked = run(defaultDesk("cli"), { type: "select", part: "@ldr" });
  expect({ selected: picked.selected, part: picked.cards.part, latest: phoneCard(picked) }).toEqual({ selected: "@ldr", part: "open", latest: "part" });
  const closed = run(picked, { type: "close", card: "part" });
  expect({ selected: closed.selected, part: closed.cards.part }).toEqual({ selected: null, part: "closed" });
});

test("a card dropped on the other rail joins it before the card it was dropped on", () => {
  const desk = run(defaultDesk("cli"), { type: "raise", card: "inputs" }, { type: "raise", card: "probes" });
  expect(railCards(desk, "right")).toEqual(["probes", "inputs"]);
  const moved = run(desk, { type: "move", card: "serial", rail: "right", before: "inputs" });
  expect(railCards(moved, "right")).toEqual(["probes", "serial", "inputs"]);
  expect(railCards(moved, "left")).toEqual([]);
  expect(run(moved, { type: "swap", card: "serial" }).rail.serial).toBe("left");
});

test("scene only keeps the layout beside it, so turning it off restores the same cards", () => {
  const desk = run(defaultDesk("cli"), { type: "raise", card: "inputs" }, { type: "raise", card: "serial" }, { type: "fold", card: "serial" }, { type: "select", part: "@knob" });
  const back = run(desk, { type: "sceneOnly", on: true }, { type: "sceneOnly", on: false });
  expect(back).toEqual(desk);
});

test("a saved desk comes back whole, the selected part too, and anything else falls back to the default", () => {
  const desk = run(defaultDesk("cli"), { type: "raise", card: "probes" }, { type: "select", part: "@ldr" }, { type: "pad", open: true }, { type: "sceneOnly", on: true });
  expect(readDesk(JSON.stringify(desk), "cli")).toEqual(desk);
  expect(readDesk("not json", "site")).toEqual(defaultDesk("site"));
  expect(readDesk(null, "cli")).toEqual(defaultDesk("cli"));
  const odd = readDesk(JSON.stringify({ cards: { part: "open", serial: "wide", nope: "open" }, order: ["inputs", "nope"], selected: "ldr" }), "site");
  // No part is selected, so the Part card stays closed. An unknown state keeps the default.
  expect({ part: odd.cards.part, serial: odd.cards.serial, first: odd.order[0], count: odd.order.length }).toEqual({
    part: "closed",
    serial: "closed",
    first: "inputs",
    count: 7,
  });
});

test("a stage too narrow for the board between two full rails folds the rail raised longest ago", () => {
  const every = run(
    defaultDesk("cli"),
    { type: "raise", card: "serial" },
    { type: "raise", card: "warnings" },
    { type: "raise", card: "network" },
    { type: "select", part: "@ldr" },
    { type: "raise", card: "probes" },
    { type: "raise", card: "inputs" },
  );
  // A 700 px window: two 260 px rails leave 144 px between them.
  expect([...crowded(every, 144, 260)].sort()).toEqual(["network", "serial", "warnings"]);
  // Raising a card on the folded rail brings it back and folds the other.
  expect([...crowded(run(every, { type: "raise", card: "serial" }), 144, 260)].sort()).toEqual(["inputs", "part", "probes"]);
  // A wide stage, or one rail with nothing open, folds nothing.
  expect(crowded(every, 400, 260).size).toBe(0);
  const oneRail = run(every, ...(["serial", "warnings", "network"] as const).map((card): DeskAction => ({ type: "close", card })));
  expect(crowded(oneRail, 144, 260).size).toBe(0);
});

test("a title press on a card the stage folded raises that rail instead of folding the card", () => {
  const every = run(
    defaultDesk("cli"),
    { type: "raise", card: "serial" },
    { type: "raise", card: "warnings" },
    { type: "raise", card: "network" },
    { type: "select", part: "@ldr" },
    { type: "raise", card: "probes" },
    { type: "raise", card: "inputs" },
  );
  const folds = crowded(every, 144, 260);
  expect(folds.has("serial")).toBe(true);
  const back = run(every, { type: titleAction(folds.has("serial")), card: "serial" });
  expect({ serial: back.cards.serial, latest: back.raised.at(-1) }).toEqual({ serial: "open", latest: "serial" });
  const now = crowded(back, 144, 260);
  expect([now.has("serial"), now.has("inputs")]).toEqual([false, true]);
  expect(run(back, { type: titleAction(false), card: "serial" }).cards.serial).toBe("folded");
});

test("a chip on a card the stage folds to its title reads unpressed, and one press unfolds and raises it", () => {
  const every = run(
    defaultDesk("cli"),
    { type: "raise", card: "serial" },
    { type: "raise", card: "warnings" },
    { type: "raise", card: "network" },
    { type: "select", part: "@ldr" },
    { type: "raise", card: "probes" },
    { type: "raise", card: "inputs" },
  );
  // A 700 px window folds the left rail, raised longest ago.
  const folds = crowded(every, 144, 260);
  expect(folds.has("serial")).toBe(true);
  expect([pressed(every, "serial", false, folds), pressed(every, "inputs", false, folds)]).toEqual([false, true]);
  const back = run(every, { type: "chip", card: "serial", phone: false, folds });
  expect({ serial: back.cards.serial, latest: back.raised.at(-1) }).toEqual({ serial: "open", latest: "serial" });
  // The left rail is back, and the right one folds in its place.
  const now = crowded(back, 144, 260);
  expect([now.has("serial"), now.has("inputs")]).toEqual([false, true]);
  expect(pressed(back, "serial", false, now)).toBe(true);
  // A chip on a card folded by its own title opens it too, and on a card that shows closes it.
  const folded = run(back, { type: "fold", card: "serial" });
  expect(pressed(folded, "serial", false, new Set())).toBe(false);
  expect(run(folded, { type: "chip", card: "serial", phone: false, folds: new Set() }).cards.serial).toBe("open");
  expect(run(back, { type: "chip", card: "serial", phone: false, folds: now }).cards.serial).toBe("closed");
});

describe("the chips", () => {
  const nothing: Seen = { printed: false, warned: false, diagnosed: false, settable: false, networked: false, probes: 0, tested: false };
  const shown = (surface: Surface, seen: Partial<Seen> = {}, open: CardId[] = []) =>
    chips(open.reduce((desk, card) => deskReducer(desk, { type: "raise", card }), defaultDesk(surface)), surface, { ...nothing, ...seen });

  test("shows none on the site for a circuit that gives nothing, and Probes on a person's own computer", () => {
    expect(shown("site")).toEqual([]);
    expect(shown("cli")).toEqual(["probes"]);
  });

  test("shows Serial once the sketch printed", () => {
    expect(shown("site", { printed: true })).toEqual(["serial"]);
    expect(shown("cli", { printed: true })).toEqual(["serial", "probes"]);
  });

  test("shows Warnings on both for one the scene does not accept", () => {
    expect(shown("site", { warned: true, diagnosed: true })).toEqual(["warnings"]);
    expect(shown("cli", { warned: true, diagnosed: true })).toEqual(["warnings", "probes"]);
  });

  test("shows a warning the scene accepts only on a person's own computer", () => {
    expect(shown("site", { diagnosed: true })).toEqual([]);
    expect(shown("cli", { diagnosed: true })).toEqual(["warnings", "probes"]);
  });

  test("shows Inputs when the scene has something to set", () => {
    expect(shown("site", { settable: true })).toEqual(["inputs"]);
  });

  test("shows Network once a board did something on one", () => {
    expect(shown("site", { networked: true })).toEqual(["network"]);
  });

  test("shows Test first once the session says what the last run found", () => {
    expect(shown("cli", { tested: true, printed: true })).toEqual(["test", "serial", "probes"]);
    expect(shown("site", { printed: true })).not.toContain("test");
  });

  test("shows Probes on the site once one is pinned", () => {
    expect(shown("site", { probes: 1 })).toEqual(["probes"]);
  });

  test("keeps the chip of a card that is up, in one order", () => {
    expect(shown("site", { settable: true, printed: true }, ["network", "warnings"])).toEqual(["serial", "warnings", "inputs", "network"]);
  });

  test("gives the Part card none", () => {
    expect(shown("site", {}, ["part"])).toEqual([]);
  });
});
