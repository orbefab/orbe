// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { type CardId, EMPTY_DESK } from "./desk";
import { background } from "./backgrounds";
import { ChipRow, MoreMenu, type ViewProps } from "./desk-view";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}

// React runs act() only when the test environment says so.
globalThis.IS_REACT_ACT_ENVIRONMENT = true;

const roots: Root[] = [];

afterEach(() => {
  for (const root of roots) act(() => root.unmount());
  roots.length = 0;
  document.body.replaceChildren();
});

function render(node: React.ReactNode): HTMLElement {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => root.render(node));
  return host;
}

test("each button is pressed while its card shows or the probe is on, counts what its card missed, and says whether a key pressed it", () => {
  const setProbing = vi.fn();
  const toggle = vi.fn<(card: CardId, keys: boolean) => void>();
  const host = render(<ChipRow cards={["inputs", "serial"]} probing setProbing={setProbing} shown={new Set<CardId>(["inputs"])} toggle={toggle} unread={{ inputs: 9, serial: 4 }} />);
  const chips = [...host.querySelectorAll<HTMLElement>("button")];
  expect(chips.map((chip) => [chip.textContent, chip.getAttribute("aria-pressed")])).toEqual([["Inputs", "true"], ["Serial4", "false"], ["Probes", "true"]]);
  act(() => void chips[1]?.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 })));
  act(() => void chips[0]?.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 })));
  expect(toggle.mock.calls).toEqual([["serial", false], ["inputs", true]]);
  act(() => chips[2]?.click());
  expect(setProbing.mock.calls).toEqual([[false]]);
});

function view(more: Partial<ViewProps> = {}): ViewProps {
  return { desk: EMPTY_DESK, dispatch: vi.fn(), printed: false, seeThrough: true, setSeeThrough: vi.fn(), current: false, setCurrent: vi.fn(), full: null, ...more };
}

function menu(props: Partial<Parameters<typeof MoreMenu>[0]> = {}) {
  const host = render(<MoreMenu live size={{ width: 700, height: 400 }} touch={false} view={view()} {...props} />);
  const more = host.querySelector<HTMLElement>("[data-testid=more]");
  act(() => more?.click());
  const open = () => host.querySelector("[data-testid=more-menu]");
  const rows = () => [...(open()?.querySelectorAll("button") ?? [])];
  return { more, open, rows, labels: () => rows().flatMap((row) => row.querySelector("span")?.textContent ?? []) };
}

test("More keeps open while a person tries backgrounds, and marks the one picked", () => {
  const { open } = menu();
  const choice = (id: string) => open()?.querySelector<HTMLElement>(`[data-testid=background-${id}]`);
  act(() => choice("blueprint")?.click());
  expect(background().id).toBe("blueprint");
  expect(choice("blueprint")?.getAttribute("aria-pressed")).toBe("true");
  expect(open()?.querySelectorAll('[data-testid=backgrounds] [aria-pressed="true"]')).toHaveLength(1);
});

test("More lists the controls the bar has no room for", () => {
  expect(menu().labels()).toEqual(["Show the current", "View cube", "Only the circuit"]);
  expect(menu({ view: view({ printed: true }) }).labels()).toContain("See through the case");
  // A part on its own runs no session, so nothing there can be probed or hidden.
  expect(menu({ live: false }).labels()).toEqual(["View cube"]);
});

test("a row names its key for a mouse and none for a finger", () => {
  expect(menu().rows()[0]?.textContent).toBe("Show the currentC");
  expect(menu({ touch: true }).rows()[0]?.textContent).toBe("Show the current");
});

test("More opens a card, and carries the count of what waits in it until it is open", () => {
  const toggle = vi.fn<(card: CardId) => void>();
  const { more, rows, open } = menu({ cards: ["network"], toggle, unread: { network: 3 } });
  expect([rows()[0]?.textContent, rows()[0]?.getAttribute("aria-pressed")]).toEqual(["Network3", "false"]);
  expect(more?.textContent).toBe("");
  act(() => rows()[0]?.click());
  expect(toggle).toHaveBeenCalledWith("network");
  expect([open(), more?.textContent]).toEqual([null, "3"]);
});

test("a choice closes More and gives the focus back", () => {
  const setCurrent = vi.fn();
  const { more, open, rows } = menu({ view: view({ setCurrent }) });
  act(() => rows()[0]?.click());
  expect(setCurrent).toHaveBeenCalledWith(true);
  expect(open()).toBeNull();
  expect(document.activeElement).toBe(more);
});

test("Escape closes More and reaches nothing else, and a press outside closes it too", () => {
  const { open, more } = menu();
  const heard = vi.fn();
  window.addEventListener("keydown", heard);
  act(() => void document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
  window.removeEventListener("keydown", heard);
  expect(open()).toBeNull();
  expect(heard).not.toHaveBeenCalled();
  act(() => more?.click());
  expect(open()).not.toBeNull();
  act(() => void document.body.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })));
  expect(open()).toBeNull();
});
