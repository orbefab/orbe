import { describe, expect, test } from "vitest";
import { type CardId, defaultDesk, type Desk, type DeskAction, deskReducer, railCards, readDesk, type Seen, type Surface, tucked, without } from "./desk";
import { cardsShown } from "./overlay";

const run = (desk: Desk, ...actions: DeskAction[]) => actions.reduce(deskReducer, desk);
const opening = (...cards: CardId[]) => run(defaultDesk("cli"), ...cards.map((card): DeskAction => ({ type: "open", card })));
const openCards = (desk: Desk) => [...desk.open].sort();
/** The cards that show, the latest first. */
const shown = (desk: Desk, width: number, height: number) => [...cardsShown(desk, { width, height })];

test("each surface starts with every card closed", () => {
  for (const surface of ["cli", "site"] as const) {
    expect(openCards(defaultDesk(surface))).toEqual([]);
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
  const byHand = opening("serial");
  expect(openCards(readDesk(JSON.stringify(byHand), "cli"))).toEqual(["serial"]);
});

test("Serial opening by itself on a phone does not cover the card a person has up", () => {
  const desk = run(defaultDesk("cli"), { type: "select", part: "@ldr" }, { type: "printed" });
  expect(shown(desk, 390, 800)).toEqual(["part"]);
});

test("a page with no last test shows no card for it, and the saved desk keeps it", () => {
  const desk = run(defaultDesk("cli"), { type: "open", card: "test" }, { type: "open", card: "probes" });
  expect(openCards(without(desk, "test"))).toEqual(["probes"]);
  expect(openCards(desk)).toEqual(["probes", "test"]);
});

test("a phone shows the inputs and one more card, and the one before comes back when that closes", () => {
  const two = opening("probes", "inputs", "serial");
  expect(shown(two, 390, 800)).toEqual(["serial", "inputs"]);
  expect(shown(run(two, { type: "open", card: "probes" }), 390, 800)).toEqual(["probes", "inputs"]);
  expect(shown(run(two, { type: "close", card: "serial" }), 390, 800)).toEqual(["inputs", "probes"]);
});

test("a rail short of room hides the card opened longest ago, which shows again once there is room", () => {
  const desk = opening("serial", "warnings", "network");
  expect(shown(desk, 1280, 460)).toEqual(["network", "warnings"]);
  expect(shown(run(desk, { type: "open", card: "serial" }), 1280, 460)).toEqual(["serial", "network"]);
  expect(shown(run(desk, { type: "close", card: "network" }), 1280, 460)).toEqual(["warnings", "serial"]);
  expect(shown(desk, 1280, 900)).toHaveLength(3);
  // However short, the latest shows.
  expect(shown(desk, 1280, 100)).toEqual(["network"]);
});

test("the inputs take room from the rails only where they do not fit between them", () => {
  const desk = opening("serial", "inputs");
  expect(shown(desk, 1280, 400)).toEqual(["inputs", "serial"]);
  expect(shown(desk, 700, 400)).toEqual(["inputs"]);
  expect(shown(run(desk, { type: "open", card: "serial" }), 700, 400)).toEqual(["serial"]);
  expect(shown(desk, 700, 600)).toEqual(["inputs", "serial"]);
});

test("a click on a part selects it and raises the Part card, and closing the card drops the selection", () => {
  const picked = run(defaultDesk("cli"), { type: "select", part: "@ldr" });
  expect({ selected: picked.selected, open: picked.open }).toEqual({ selected: "@ldr", open: ["part"] });
  const closed = run(picked, { type: "close", card: "part" });
  expect({ selected: closed.selected, open: closed.open }).toEqual({ selected: null, open: [] });
});

test("a card dropped on the other rail joins it before the card it was dropped on", () => {
  const desk = run(defaultDesk("cli"), { type: "open", card: "probes" }, { type: "select", part: "@ldr" });
  const on = (desk: Desk, rail: "left" | "right") => railCards(desk, rail, new Set(desk.open));
  expect(on(desk, "right")).toEqual(["part", "probes"]);
  const moved = run(desk, { type: "move", card: "serial", rail: "right", before: "probes" });
  expect(on(moved, "right")).toEqual(["part", "serial", "probes"]);
  expect(on(moved, "left")).toEqual([]);
  expect(run(moved, { type: "swap", card: "serial" }).rail.serial).toBe("left");
});

test("scene only keeps the layout beside it, so turning it off restores the same cards", () => {
  const desk = run(defaultDesk("cli"), { type: "open", card: "probes" }, { type: "open", card: "serial" }, { type: "select", part: "@knob" });
  const back = run(desk, { type: "sceneOnly", on: true }, { type: "sceneOnly", on: false });
  expect(back).toEqual(desk);
});

test("a saved desk comes back whole, the selected part too, and anything else falls back to the default", () => {
  const desk = run(defaultDesk("cli"), { type: "open", card: "probes" }, { type: "select", part: "@ldr" }, { type: "sceneOnly", on: true });
  expect(readDesk(JSON.stringify(desk), "cli")).toEqual(desk);
  expect(readDesk("not json", "site")).toEqual(defaultDesk("site"));
  expect(readDesk(null, "cli")).toEqual(defaultDesk("cli"));
  const odd = readDesk(JSON.stringify({ open: ["part", "nope", "network", 3], rail: { inputs: "left", serial: "up" }, order: ["network", "nope"], selected: "ldr" }), "site");
  // No part is selected, so the Part card stays closed. The inputs never leave their place over the bar.
  expect({ open: odd.open, inputs: odd.rail.inputs, serial: odd.rail.serial, first: odd.order[0], count: odd.order.length }).toEqual({
    open: ["network"],
    inputs: null,
    serial: "left",
    first: "network",
    count: 7,
  });
});

test("a desk saved with a state for each card opens, and a card folded to its title there is closed", () => {
  const saved = { cards: { serial: "folded", probes: "open", network: "open", part: "closed" }, raised: ["network", "serial", "probes"], inputs: true };
  expect(readDesk(JSON.stringify(saved), "cli").open).toEqual(["network", "probes", "inputs"]);
});

test("a window too narrow for the board between two rails shows the rail opened last", () => {
  const every = run(opening("serial", "warnings", "network"), { type: "select", part: "@ldr" }, { type: "open", card: "probes" });
  expect(shown(every, 815, 768)).toEqual(["probes", "part"]);
  expect(shown(run(every, { type: "open", card: "serial" }), 815, 768)).toEqual(["serial", "network", "warnings"]);
  expect(shown(every, 816, 768)).toHaveLength(5);
});

describe("the cards More lists", () => {
  const nothing: Seen = { warned: false, diagnosed: false, networked: false };
  const shown = (surface: Surface, seen: Partial<Seen> = {}, open: CardId[] = []) =>
    tucked(open.reduce((desk, card) => deskReducer(desk, { type: "open", card }), defaultDesk(surface)), surface, { ...nothing, ...seen });

  test("are none for a circuit that gives nothing, but for Probes on the site, whose bar has no chip for it", () => {
    expect([shown("site"), shown("cli"), shown("cli", {}, ["probes"])]).toEqual([["probes"], [], []]);
  });

  test("have Warnings for one the scene does not accept, and on a person's own computer for any", () => {
    expect([shown("site", { warned: true, diagnosed: true }), shown("cli", { warned: true, diagnosed: true })]).toEqual([["warnings", "probes"], ["warnings"]]);
    expect([shown("site", { diagnosed: true }), shown("cli", { diagnosed: true })]).toEqual([["probes"], ["warnings"]]);
  });

  test("have Network once a board did something on one, and keep a card that is up", () => {
    expect(shown("cli", { networked: true })).toEqual(["network"]);
    expect(shown("cli", {}, ["network", "warnings", "part"])).toEqual(["warnings", "network"]);
  });
});
