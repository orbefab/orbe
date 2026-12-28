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
  act(() => void target.dispatchEvent(pointer("pointerdown", first.x, first.y)));
  for (const point of rest) act(() => void target.dispatchEvent(pointer("pointermove", point.x, point.y)));
  act(() => {
    target.dispatchEvent(pointer("pointerup", last.x, last.y));
    target.dispatchEvent(new MouseEvent("click", { bubbles: true, button: 0, cancelable: true, clientX: last.x, clientY: last.y }));
  });
}

function renderCard(moves = true) {
  const calls = { close: 0, swap: 0, drop: [] as number[] };
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  const move = { swap: () => void (calls.swap += 1), drop: (x: number) => void calls.drop.push(x) };
  act(() =>
    root.render(
      <Card id="serial" move={moves ? move : undefined} onClose={() => void (calls.close += 1)} title="Serial">
        log
      </Card>,
    ),
  );
  const header = host.querySelector("header") as HTMLElement;
  return { calls, header, title: header.querySelector("h2") as HTMLElement };
}

test("a drag past the threshold moves the card, and a click or a shorter move on its title does nothing", () => {
  const { calls, header, title } = renderCard();
  gesture(title, [{ x: 40, y: 8 }, { x: 40 + DRAG_PX - 1, y: 8 }]);
  expect(calls).toEqual({ close: 0, swap: 0, drop: [] });
  act(() => void title.dispatchEvent(pointer("pointerdown", 0, 0)));
  act(() => void title.dispatchEvent(pointer("pointermove", DRAG_PX, 0)));
  expect(header.closest("section")?.style.transform).toBe(`translate(${DRAG_PX}px, 0px)`);
  act(() => void title.dispatchEvent(pointer("pointerup", DRAG_PX, 0)));
  expect(calls).toEqual({ close: 0, swap: 0, drop: [DRAG_PX] });
  expect(header.closest("section")?.style.transform).toBe("");
});

test("a card with one place has a name and a × alone, and stays where it is", () => {
  const { calls, header, title } = renderCard(false);
  gesture(title, [{ x: 0, y: 0 }, { x: 5 * DRAG_PX, y: 0 }]);
  expect(calls).toEqual({ close: 0, swap: 0, drop: [] });
  expect([...header.querySelectorAll("button")].map((button) => button.getAttribute("aria-label"))).toEqual(["Close Serial"]);
});

test("move and close keep their own clicks", () => {
  const { calls, header } = renderCard();
  gesture(header.querySelector('[aria-label="Move Serial to the other side"]') as Element, [{ x: 300, y: 8 }]);
  gesture(header.querySelector('[aria-label="Close Serial"]') as Element, [{ x: 340, y: 8 }]);
  expect(calls).toEqual({ close: 1, swap: 1, drop: [] });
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
  act(() => root.render(<SerialBody lines={2} source={source} />));
  expect(host.textContent).toBe("No serial output yet.");
  say([{ ref: "left", port: "USART0", from: 0, text: "hello from left" }]);
  expect(host.textContent).toBe("hello from left");
  say([{ ref: "right", port: "USART0", from: 0, text: "hello from right" }]);
  expect([...host.querySelectorAll("section")].map((port) => [port.querySelector("h3")?.textContent, port.querySelector("pre")?.textContent])).toEqual([
    ["left USART0", "hello from left"],
    ["right USART0", "hello from right"],
  ]);
});

test("Serial starts at its first lines, grows with its text and never shrinks while it stays open", () => {
  // One line of text is 20 px tall here, and happy-dom lays nothing out.
  const real = Object.getOwnPropertyDescriptor(Element.prototype, "scrollHeight") as PropertyDescriptor;
  Object.defineProperty(Element.prototype, "scrollHeight", { configurable: true, get: function (this: Element) { return 20 * (this.textContent ?? "").split("\n").length + 4; } });
  try {
    let say: (message: ToViewer) => void = () => {};
    const source = { subscribe: (listener: typeof say) => ((say = listener), () => {}) } as unknown as SessionSource;
    const host = document.createElement("div");
    const root = createRoot(host);
    roots.push(root);
    act(() => root.render(<SerialBody lines={2} source={source} />));
    const tall = (text?: string) => {
      if (text !== undefined) act(() => say({ type: "frame", serial: [{ ref: "nano", port: "USART0", from: 0, text, replace: true }] } as unknown as FrameMessage));
      return host.querySelector<HTMLElement>("[data-testid=serial]")?.style.height;
    };
    expect([tall(), tall("ready"), tall("a\nb\nc\nd"), tall("ready")]).toEqual(["44px", "44px", "84px", "84px"]);
    act(() => say({ type: "scene" } as ToViewer));
    expect(tall()).toBe("84px");
  } finally {
    Object.defineProperty(Element.prototype, "scrollHeight", real);
  }
});
