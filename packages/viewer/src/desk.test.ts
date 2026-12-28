import { expect, test } from "vitest";
import { type Desk, type DeskAction, deskReducer, EMPTY_DESK, readDesk, without } from "./desk";

const run = (desk: Desk, ...actions: DeskAction[]) => actions.reduce(deskReducer, desk);

test("the inputs and Serial are open together, and either closes alone", () => {
  const both = run(EMPTY_DESK, { type: "open", card: "serial" }, { type: "open", card: "inputs" });
  expect(both.open).toEqual(["serial", "inputs"]);
  expect(run(both, { type: "close", card: "inputs" }).open).toEqual(["serial"]);
  expect(run(both, { type: "close", card: "serial" }).open).toEqual(["inputs"]);
});

test("a part's card or Network takes Serial's place, and leaves it empty when it closes", () => {
  const both = run(EMPTY_DESK, { type: "open", card: "inputs" }, { type: "open", card: "serial" });
  const part = run(both, { type: "select", part: "@ldr" });
  expect([part.open, part.selected]).toEqual([["inputs", "part"], "@ldr"]);
  for (const action of [{ type: "select", part: null }, { type: "close", card: "part" }] as const) {
    const closed = run(part, action);
    expect([closed.open, closed.selected]).toEqual([["inputs"], null]);
  }
  const network = run(part, { type: "open", card: "network" });
  expect([network.open, network.selected]).toEqual([["inputs", "network"], null]);
  expect(run(network, { type: "close", card: "network" }).open).toEqual(["inputs"]);
});

test("a page with no last test shows no card for it, and the saved desk keeps it", () => {
  const desk = run(EMPTY_DESK, { type: "open", card: "test" });
  expect([without(desk, "test").open, desk.open]).toEqual([[], ["test"]]);
});

test("a saved desk comes back whole, and anything else falls back to the default", () => {
  const desk = run(EMPTY_DESK, { type: "open", card: "inputs" }, { type: "select", part: "@ldr" }, { type: "side", side: "right" }, { type: "sceneOnly", on: true });
  expect(readDesk(JSON.stringify(desk))).toEqual(desk);
  expect(readDesk("not json")).toEqual(EMPTY_DESK);
  expect(readDesk(null)).toEqual(EMPTY_DESK);
  // No part is selected, so the Part card stays closed.
  expect(readDesk(JSON.stringify({ open: ["network", "part", "nope", 3], side: "up", selected: "ldr" }))).toEqual({ ...EMPTY_DESK, open: ["network"] });
});

test("a desk saved with a state for each card opens, and a card folded to its title there is closed", () => {
  const saved = { cards: { serial: "folded", probes: "open", network: "open", part: "closed" }, raised: ["network", "serial", "probes"], inputs: true };
  expect(readDesk(JSON.stringify(saved)).open).toEqual(["network", "inputs"]);
});
