// @vitest-environment happy-dom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, test } from "vitest";
import { defaultDesk } from "./desk";
import { ChipRow } from "./desk-view";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}

// React runs act() only when the test environment says so.
globalThis.IS_REACT_ACT_ENVIRONMENT = true;

function chips(networked: boolean, network: "open" | "closed", settable = true): string[] {
  const base = defaultDesk("cli");
  const desk = { ...base, cards: { ...base.cards, network } };
  const box = document.createElement("div");
  const root = createRoot(box);
  act(() => root.render(<ChipRow desk={desk} dispatch={() => {}} folds={new Set()} networked={networked} phone={false} settable={settable} unread={{}} />));
  const ids = [...box.querySelectorAll("[data-testid^=chip-]")].map((chip) => chip.getAttribute("data-testid") ?? "");
  act(() => root.unmount());
  return ids;
}

test("the Network chip shows once the session sent a network line, or while its card is open", () => {
  expect(chips(false, "closed")).toEqual(["chip-serial", "chip-warnings", "chip-inputs", "chip-probes"]);
  expect(chips(true, "closed")).toContain("chip-network");
  expect(chips(false, "open")).toContain("chip-network");
});

test("a scene with nothing to set has no Inputs chip", () => {
  expect(chips(false, "closed", false)).toEqual(["chip-serial", "chip-warnings", "chip-probes"]);
});
