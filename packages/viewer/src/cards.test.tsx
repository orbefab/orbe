// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test } from "vitest";
import { Card, DRAG_PX, NetworkBody, SerialBody } from "./cards";
import { NETWORK_TRIMMED } from "./network";
import type { FrameMessage, ToViewer } from "./protocol";
import type { SessionSource } from "./session";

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

function pointer(type: "pointerdown" | "pointermove" | "pointerup", x: number, y: number): PointerEvent {
  return new PointerEvent(type, {
    bubbles: true,
    button: 0,
    buttons: type === "pointerup" ? 0 : 1,
    cancelable: true,
    clientX: x,
    clientY: y,
    isPrimary: true,
    pointerId: 1,
    pointerType: "mouse",
  });
}

/** The pointer sequence a click or a drag sends, then the click a browser fires on release. */
function gesture(target: Element, points: readonly { readonly x: number; readonly y: number }[]) {
  const [first, ...rest] = points;
  if (first === undefined) throw new Error("a gesture needs a point");
  const last = rest.at(-1) ?? first;
  act(() => {
    target.dispatchEvent(pointer("pointerdown", first.x, first.y));
    for (const point of rest) target.dispatchEvent(pointer("pointermove", point.x, point.y));
    target.dispatchEvent(pointer("pointerup", last.x, last.y));
    target.dispatchEvent(new MouseEvent("click", { bubbles: true, button: 0, cancelable: true, clientX: last.x, clientY: last.y }));
  });
}

function renderCard(wide = true) {
  const calls = { fold: 0, close: 0, swap: 0, drop: [] as [number, number][] };
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => {
    root.render(
      <Card
        badge={0}
        folded={false}
        id="serial"
        onClose={() => {
          calls.close += 1;
        }}
        onDrop={(x, y) => {
          calls.drop.push([x, y]);
        }}
        onFold={() => {
          calls.fold += 1;
        }}
        onSwap={() => {
          calls.swap += 1;
        }}
        title="Serial"
        wide={wide}
      >
        log
      </Card>,
    );
  });
  const header = host.querySelector("header");
  if (header === null) throw new Error("the card has no title bar");
  return { calls, header };
}

const barOf = (header: HTMLElement) => {
  const bar = header.querySelector("span.flex-1");
  if (bar === null) throw new Error("the title bar has no space beside the title");
  return bar;
};

test("a click on the title bar, away from its button, folds the card", () => {
  const { calls, header } = renderCard();
  gesture(barOf(header), [{ x: 200, y: 8 }]);
  expect(calls.fold).toBe(1);
  expect(calls.drop).toEqual([]);
  expect(calls.close).toBe(0);
  expect(calls.swap).toBe(0);
});

test("a drag past the threshold moves the card and does not fold it", () => {
  const { calls, header } = renderCard();
  const bar = barOf(header);
  const end = { x: DRAG_PX, y: 0 };
  act(() => {
    bar.dispatchEvent(pointer("pointerdown", 0, 0));
    bar.dispatchEvent(pointer("pointermove", end.x, end.y));
  });
  expect(header.closest("section")?.style.transform).toBe(`translate(${end.x}px, ${end.y}px)`);
  act(() => {
    bar.dispatchEvent(pointer("pointerup", end.x, end.y));
    bar.dispatchEvent(new MouseEvent("click", { bubbles: true, button: 0, cancelable: true, clientX: end.x, clientY: end.y }));
  });
  expect(calls.fold).toBe(0);
  expect(calls.drop).toEqual([[end.x, end.y]]);
});

test("a short move on the title bar still folds, and the title button folds once", () => {
  const { calls, header } = renderCard();
  gesture(barOf(header), [
    { x: 40, y: 8 },
    { x: 40 + DRAG_PX - 1, y: 8 },
  ]);
  expect(calls.fold).toBe(1);
  expect(calls.drop).toEqual([]);

  const title = header.querySelector("button");
  if (title === null) throw new Error("the title is not a button");
  gesture(title, [{ x: 12, y: 8 }]);
  expect(calls.fold).toBe(2);
  expect(title.getAttribute("aria-expanded")).toBe("true");
});

test("the title button folds from its click, which is what the keyboard sends", () => {
  const { calls, header } = renderCard();
  const title = header.querySelector("button");
  if (title === null || title.tagName !== "BUTTON") throw new Error("the title is not a button");
  act(() => title.dispatchEvent(new MouseEvent("click", { bubbles: true, button: 0, cancelable: true })));
  expect(calls.fold).toBe(1);
});

test("a click on a narrow card's title bar folds it, and a drag does not", () => {
  const { calls, header } = renderCard(false);
  gesture(barOf(header), [{ x: 80, y: 8 }]);
  expect(calls.fold).toBe(1);
  expect(calls.drop).toEqual([]);
  gesture(barOf(header), [
    { x: 0, y: 0 },
    { x: DRAG_PX, y: 0 },
  ]);
  expect({ fold: calls.fold, drop: calls.drop }).toEqual({ fold: 1, drop: [] });
  expect(header.closest("section")?.style.transform ?? "").toBe("");
});

test("move and close keep their own clicks", () => {
  const { calls, header } = renderCard();
  const move = header.querySelector('[aria-label="Move Serial to the other side"]');
  const close = header.querySelector('[aria-label="Close Serial"]');
  if (move === null || close === null) throw new Error("the title bar is missing a button");
  gesture(move, [{ x: 300, y: 8 }]);
  gesture(close, [{ x: 340, y: 8 }]);
  expect({ fold: calls.fold, swap: calls.swap, close: calls.close, drop: calls.drop }).toEqual({ fold: 0, swap: 1, close: 1, drop: [] });
});

test("the Network card lists each line with its time, follows new lines and starts again on a new scene", () => {
  const listeners = new Set<(message: ToViewer) => void>();
  const source: SessionSource = {
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    send: () => Promise.reject(new Error("no session")),
    close() {},
  };
  const say = (message: ToViewer) => act(() => listeners.forEach((listener) => listener(message)));
  const frame = (network: FrameMessage["network"]) => ({ type: "frame", seq: 0, t_ps: 0, state: "playing", pins: [], led_a: [], switches: [], pixel_rgb: [], diagnostics: 0, network }) as FrameMessage;
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => root.render(<NetworkBody source={source} />));
  const shown = () => [...host.querySelectorAll('[data-testid="network-line"]')].map((line) => line.textContent);
  expect(host.textContent).toContain("No network lines yet.");
  say(frame({ from: 0, lines: [{ t_ps: 1_500_000_000_000, text: "mqtt board connected as devkitc-relay" }] }));
  say(frame({ from: 1, lines: [{ t_ps: 2_250_000_000_000, text: "mqtt broker pub cmd/relay on" }] }));
  expect(shown()).toEqual(["1.500 s mqtt board connected as devkitc-relay", "2.250 s mqtt broker pub cmd/relay on"]);
  say(frame({ from: 40, lines: [{ t_ps: 9e12, text: "home down" }], replace: true, trimmed: true }));
  expect(shown()).toEqual(["9.000 s home down"]);
  expect(host.textContent).toContain(NETWORK_TRIMMED);
  say({ type: "scene" } as ToViewer);
  expect(shown()).toEqual([]);
});

test("the serial card names each port once two have printed", () => {
  const said: ((message: ToViewer) => void)[] = [];
  const source = {
    subscribe(listener: (message: ToViewer) => void) {
      said.push(listener);
      return () => {};
    },
  } as unknown as SessionSource;
  const say = (serial: FrameMessage["serial"]) => act(() => said.forEach((listener) => listener({ type: "frame", serial } as FrameMessage)));
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => root.render(<SerialBody source={source} />));
  expect(host.textContent).toBe("No serial output yet.");
  say([{ ref: "left", port: "USART0", from: 0, text: "hello from left" }]);
  expect(host.textContent).toBe("hello from left");
  say([{ ref: "right", port: "USART0", from: 0, text: "hello from right" }]);
  expect([...host.querySelectorAll("section")].map((port) => [port.querySelector("h3")?.textContent, port.querySelector("pre")?.textContent])).toEqual([
    ["left USART0", "hello from left"],
    ["right USART0", "hello from right"],
  ]);
});
