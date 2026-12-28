// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Matrix4 } from "three";
import { afterEach, beforeEach, expect, type Mock, test, vi } from "vitest";
import { storedWord } from "../stored";
import { useTurnKeys } from "./hands";
import { showCube, TurnMarker } from "./marker";
import { type Camera, createTurn, type Turn } from "./turn";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}
globalThis.IS_REACT_ACT_ENVIRONMENT = true;

const roots: Root[] = [];
afterEach(() => {
  for (const root of roots) act(() => root.unmount());
  roots.length = 0;
  document.body.replaceChildren();
});

let turn: Turn;
let camera: { [K in keyof Camera]: Mock<Camera[K]> };
beforeEach(() => {
  turn = createTurn();
  camera = { turn: vi.fn(), move: vi.fn(), zoom: vi.fn(), go: vi.fn(), closer: vi.fn() };
  turn.attach(camera);
  act(() => showCube(true));
});

function render(node: React.ReactNode): HTMLElement {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => root.render(node));
  return host;
}

test("each side of the cube is a button with a name", () => {
  const names = [...render(<TurnMarker small={false} turn={turn} />).querySelectorAll("[role=group] button")].map((each) => each.getAttribute("aria-label")).sort();
  expect(names).toEqual(["Back view", "Below view", "Front view", "Left view", "Right view", "Top view"]);
});

test("the cube hides when it is turned off and the page keeps that, and the house still shows once the view has moved", () => {
  const host = render(<TurnMarker small turn={turn} />);
  const find = (id: string) => host.querySelector<HTMLElement>(`[data-testid=turn-${id}]`);
  expect(find("cube")).not.toBeNull();
  const kept = vi.spyOn(storedWord, "set");
  act(() => showCube(false));
  expect(find("cube")).toBeNull();
  expect(kept).toHaveBeenCalledWith("orbe-viewer-cube", "off");
  expect(find("home")?.inert).toBe(true);
  act(() => turn.tell({ rotation: new Matrix4(), polar: 1, azimuth: 0 }, { side: null, home: false }));
  expect(find("home")?.inert).toBe(false);
  act(() => find("home")?.click());
  expect(camera.go).toHaveBeenCalledWith("home");
});

test("a press goes to a side, a side the view is on reads pressed, and the house shows away from home", () => {
  const host = render(<TurnMarker small={false} turn={turn} />);
  const find = (id: string) => host.querySelector<HTMLElement>(`[data-testid=turn-${id}]`);
  act(() => find("top")?.click());
  expect(camera.go).toHaveBeenCalledWith("top");
  expect(find("home")?.className).toContain("opacity-0");
  act(() => turn.tell({ rotation: new Matrix4(), polar: 0, azimuth: 0 }, { side: "top", home: false }));
  expect(find("top")?.getAttribute("aria-pressed")).toBe("true");
  expect(find("home")?.className).not.toContain("opacity-0");
  act(() => find("home")?.click());
  expect(camera.go).toHaveBeenLastCalledWith("home");
});

test("a finger's drag on a side turns the view to its end, and presses nothing", () => {
  const host = render(<TurnMarker small turn={turn} />);
  const cube = host.querySelector("[data-testid=turn-cube]") as HTMLElement;
  const side = host.querySelector("[data-testid=turn-front]") as HTMLElement;
  cube.setPointerCapture = vi.fn();
  const send = (type: string, clientX = 0) => act(() => void side.dispatchEvent(new PointerEvent(type, { bubbles: true, pointerId: 4, pointerType: "touch", isPrimary: true, button: 0, clientX })));
  send("pointerdown");
  send("pointermove", 10);
  // The browser takes the finger from the button it landed on.
  send("lostpointercapture", 10);
  send("pointermove", 30);
  send("pointerup", 30);
  expect(camera.turn).toHaveBeenCalledTimes(2);
  expect(camera.go).not.toHaveBeenCalled();
});

function Keys({ scrolls, box }: { scrolls: boolean; box: HTMLElement }) {
  useTurnKeys(turn, box, scrolls);
  return null;
}
const press = (on: Element, key: string, more = {}) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more });
  act(() => void on.dispatchEvent(event));
  return event.defaultPrevented;
};

test("arrows turn, Shift moves, plus and minus zoom, and T, U and F go places", () => {
  render(<Keys box={document.body} scrolls={false} />);
  press(document.body, "ArrowRight");
  expect(camera.turn.mock.calls[0]?.[0]).toBeLessThan(0);
  press(document.body, "ArrowUp", { shiftKey: true });
  expect(camera.move.mock.calls[0]?.[1]).toBeGreaterThan(0);
  press(document.body, "+");
  press(document.body, "-");
  expect(camera.zoom.mock.calls.map(([by]) => by > 1)).toEqual([true, false]);
  for (const key of ["t", "u", "F"]) press(document.body, key);
  expect(camera.go.mock.calls).toEqual([["top"], ["below"], ["home"]]);
});

test("on a page that scrolls, the arrows are the page's until the view has the focus", () => {
  const box = document.createElement("div");
  const inside = document.createElement("button");
  box.append(inside);
  document.body.append(box);
  render(<Keys box={box} scrolls />);
  expect(press(document.body, "ArrowDown")).toBe(false);
  expect(press(inside, "ArrowDown")).toBe(true);
  expect(camera.turn).toHaveBeenCalledTimes(1);
});
