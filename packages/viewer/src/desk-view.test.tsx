// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { createCameraPad } from "./camera-rig";
import { defaultDesk, type DeskAction } from "./desk";
import { background } from "./backgrounds";
import { ChipRow, InputsChip, MoreMenu, type ViewProps, ViewTools } from "./desk-view";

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

test("each chip opens its card, reads pressed while it is open, and counts what its card missed", () => {
  const base = defaultDesk("cli");
  const desk = { ...base, cards: { ...base.cards, probes: "open" as const }, raised: ["probes" as const] };
  const dispatch = vi.fn<(action: DeskAction) => void>();
  const host = render(<ChipRow desk={desk} dispatch={dispatch} folds={new Set()} phone={false} surface="cli" unread={{ serial: 4 }} />);
  const chip = (card: string) => host.querySelector<HTMLElement>(`[data-testid=chip-${card}]`);
  expect(host.querySelectorAll("[data-testid^=chip-]")).toHaveLength(2);
  expect(chip("probes")?.getAttribute("aria-pressed")).toBe("true");
  expect(chip("probes")?.textContent).toBe("Probes");
  expect(chip("serial")?.getAttribute("aria-pressed")).toBe("false");
  expect(chip("serial")?.textContent).toBe("Serial4");
  act(() => chip("serial")?.click());
  expect(dispatch).toHaveBeenCalledWith({ type: "chip", card: "serial", phone: false, folds: new Set() });
});

test("a phone's one row on the site has no room for Probes, which More opens there", () => {
  const host = render(<ChipRow desk={defaultDesk("site")} dispatch={vi.fn()} folds={new Set()} phone surface="site" unread={{}} />);
  expect(host.textContent).toBe("Serial");
});

test("Inputs says whether its list is open and asks for the other, and whether a key asked", () => {
  const set = vi.fn<(open: boolean, keys: boolean) => void>();
  const chip = render(<InputsChip nodeRef={null} open set={set} />).querySelector<HTMLElement>("[data-testid=chip-inputs]");
  expect(chip?.getAttribute("aria-expanded")).toBe("true");
  act(() => void chip?.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 })));
  act(() => void chip?.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 })));
  expect(set.mock.calls).toEqual([[false, false], [false, true]]);
});

function view(more: Partial<ViewProps> = {}): ViewProps {
  return { mode: "tilted", setMode: vi.fn(), pad: createCameraPad(), desk: defaultDesk("site"), dispatch: vi.fn(), printed: false, seeThrough: true, setSeeThrough: vi.fn(), full: null, ...more };
}

function menu(props: Partial<Parameters<typeof MoreMenu>[0]> = {}) {
  const host = render(<MoreMenu live probing={false} size={{ width: 700, height: 400 }} setProbing={() => {}} tools={false} touch={false} view={view()} {...props} />);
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
  expect(menu().labels()).toEqual(["Probe a pin", "Camera buttons", "Only the circuit"]);
  expect(menu({ tools: true }).labels()).toEqual(["View from the top", "Frame the circuit", "Probe a pin", "Camera buttons", "Only the circuit"]);
  expect(menu({ view: view({ printed: true }) }).labels()).toContain("See through the case");
  // A part on its own runs no session, so nothing there can be probed or hidden.
  expect(menu({ live: false }).labels()).toEqual(["Camera buttons"]);
});

test("a row names its key for a mouse and none for a finger", () => {
  expect(menu().rows()[0]?.textContent).toBe("Probe a pinP");
  expect(menu({ touch: true }).rows()[0]?.textContent).toBe("Probe a pin");
});

test("More opens a card, and carries the count of what waits in all of them until it is open", () => {
  const dispatch = vi.fn<(action: DeskAction) => void>();
  const { more, rows, open } = menu({ cards: ["warnings", "network"], unread: { warnings: 2, network: 3 }, view: view({ dispatch }) });
  expect(rows().slice(0, 2).map((row) => row.textContent)).toEqual(["Warnings2", "Network3"]);
  expect(more?.textContent).toBe("");
  act(() => rows()[0]?.click());
  expect(dispatch).toHaveBeenCalledWith({ type: "chip", card: "warnings", phone: false });
  expect([open(), more?.textContent]).toEqual([null, "5"]);
});

test("a choice closes More and gives the focus back", () => {
  const setProbing = vi.fn();
  const { more, open, rows } = menu({ setProbing });
  act(() => rows()[0]?.click());
  expect(setProbing).toHaveBeenCalledWith(true);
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

test("3D or Top says which one shows, and picks the other", () => {
  const setMode = vi.fn();
  const host = render(<ViewTools {...view({ setMode })} />);
  const items = [...host.querySelectorAll<HTMLElement>("[role=radio]")];
  expect(items.map((item) => [item.textContent, item.getAttribute("aria-checked")])).toEqual([
    ["3D", "true"],
    ["Top", "false"],
  ]);
  act(() => items[1]?.click());
  expect(setMode).toHaveBeenCalledWith("top");
});
