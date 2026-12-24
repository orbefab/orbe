// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, test, vi } from "vitest";
import { type Hold, holdsOf, Notices, openWarnings, PlayControls, Project } from "./play-bar";
import type { BuiltInstance, Command, FrameMessage, Ref, SceneMessage, ToViewer } from "./protocol";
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

const frame = (more: Partial<FrameMessage>): FrameMessage => ({ type: "frame", seq: 0, t_ps: 0, state: "paused", pins: [], led_a: [], switches: [], pixel_rgb: [], diagnostics: 0, ...more });

interface Props {
  readonly hold: Hold | null;
  readonly clock: boolean;
  readonly waiting: number | null;
  readonly onlyFault: boolean;
}

/** The one button of a scene. */
const one: Hold = { ref: "@btn1", all: ["@btn1"], choose: () => {} };

function shown(first: FrameMessage, { hold = null, clock = false, waiting = null, onlyFault = false }: Partial<Props> = {}) {
  const sent: Command[] = [];
  const onWarning = vi.fn();
  const listeners = new Set<(message: ToViewer) => void>();
  const source: SessionSource = {
    subscribe(listener) {
      listeners.add(listener);
      listener(first);
      return () => listeners.delete(listener);
    },
    send: () => new Promise(() => {}),
    close() {},
  };
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  const render = (hold: Hold | null, send = (command: Command) => void sent.push(command)) =>
    act(() =>
      root.render(
        <>
          <Notices onlyFault={onlyFault} onWarning={onWarning} source={source} waiting={waiting} />
          <PlayControls clock={clock} hold={hold} phone={false} send={send} source={source} />
        </>,
      ),
    );
  render(hold);
  const next = (message: FrameMessage) => act(() => listeners.forEach((listener) => listener(message)));
  return { at: (id: string) => host.querySelector<HTMLElement>(`[data-testid="${id}"]`), sent, onWarning, next, hold: render };
}

const burning = { count: 2, message: "led1.i averages 54 mA, over its 30 mA rating", ref: "@led1.i" } as const;

test("the newest warning shows with how many more there are, and a click on it opens them", () => {
  const { at, onWarning } = shown(frame({ diagnostics: 3, warning: burning }));
  const line = at("newest-warning");
  expect(line?.textContent).toContain(burning.message);
  expect(at("more-warnings")?.textContent).toBe("+1");
  act(() => line?.click());
  expect(onWarning).toHaveBeenCalledOnce();
});

test("a session with only accepted warnings shows no line", () => {
  expect(shown(frame({ diagnostics: 3 })).at("newest-warning")).toBeNull();
});

test("the count takes every warning nothing accepted, and the fault, from before the page opened", () => {
  expect(openWarnings(null)).toBe(0);
  expect(openWarnings(frame({ diagnostics: 5 }))).toBe(0);
  expect(openWarnings(frame({ diagnostics: 5, warning: burning }))).toBe(2);
  expect(openWarnings(frame({ diagnostics: 6, warning: burning, state: "faulted", fault: "error[x] y" }))).toBe(3);
});

test("a stopped run shows the fault with its hint", () => {
  const fault = "error[solver.convergence] Newton did not converge\n  hint: run `snapshot`";
  expect(shown(frame({ state: "faulted", fault })).at("fault")?.textContent).toBe(fault);
});

test("with only the circuit showing, a fault still shows, and no warning or paused press does", () => {
  const { at, next } = shown(frame({ diagnostics: 3, warning: burning }), { waiting: 0, onlyFault: true });
  for (const note of ["newest-warning", "paused-press", "fault"]) expect(at(note), note).toBeNull();
  next(frame({ diagnostics: 4, warning: burning, state: "faulted", fault: "error[x] y" }));
  expect(at("fault")?.textContent).toBe("error[x] y");
  expect(at("newest-warning")).toBeNull();
});

test("a press while paused says what to press, and the note goes once time runs", () => {
  expect(shown(frame({}), { waiting: 0 }).at("paused-press")?.textContent).toBe("Paused. Press Play first.");
  expect(shown(frame({})).at("paused-press")).toBeNull();
  expect(shown(frame({ state: "playing" }), { waiting: 0 }).at("paused-press")).toBeNull();
  // A step so short that no frame of it says "playing" still moved time.
  expect(shown(frame({ t_ps: 1_000_000 }), { waiting: 0 }).at("paused-press")).toBeNull();
});

test("the project's name shows, and a scene with no folder shows none", () => {
  const html = (name: string | undefined) => renderToStaticMarkup(<Project name={name} />);
  expect(html("night-light")).toContain(">night-light</h1>");
  expect(html(undefined)).toBe("");
});

test("Play turns to Pause while time runs, and each sends its own command", () => {
  const { at, sent, next } = shown(frame({}));
  expect(at("play")?.getAttribute("aria-label")).toBe("Play");
  act(() => at("play")?.click());
  next(frame({ state: "playing", t_ps: 1 }));
  expect(at("play")?.getAttribute("aria-label")).toBe("Pause");
  act(() => at("play")?.click());
  expect(sent).toEqual([{ cmd: "play" }, { cmd: "pause" }]);
});

test("the clock shows only where the bar has one, to the hundredth while time runs and to the microsecond after", () => {
  expect(shown(frame({ t_ps: 1_234_567_000_000 })).at("clock")).toBeNull();
  const { at, next } = shown(frame({ state: "playing", t_ps: 1_234_567_000_000 }), { clock: true });
  expect(at("clock")?.textContent).toContain("1.23 s");
  next(frame({ t_ps: 1_234_567_000_000 }));
  expect(at("clock")?.textContent).toContain("1.234567 s");
  expect(at("clock")?.textContent).toContain("paused");
  // A screen reader reads the time with no clock too.
  expect(shown(frame({ t_ps: 1_234_567_000_000 })).at("time")?.textContent).toBe("t = 1.234567 s");
});

test("Hold to press presses its part while held and releases it after", () => {
  const { at, sent } = shown(frame({}), { hold: one });
  const hold = at("hold-to-press");
  expect(hold?.textContent).toBe("Hold to press");
  act(() => void hold?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerId: 1 })));
  expect(sent).toEqual([{ cmd: "press", ref: "@btn1" }]);
  act(() => void hold?.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, button: 0, pointerId: 1 })));
  expect(sent).toEqual([{ cmd: "press", ref: "@btn1" }, { cmd: "release", ref: "@btn1" }]);
});

const pointer = (target: HTMLElement | null, type: string) => act(() => void target?.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, pointerId: 1 })));

test("Hold to press can hold every button, read from the board's far left, but never a board's reset or boot", () => {
  const scene = (...at: [string, number, number][]) =>
    ({ built: { instances: at.map(([path, x, y]) => ({ path, pressable: path !== "nano", matrix: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, 0, 1] }) as unknown as BuiltInstance) } }) as unknown as SceneMessage;
  expect(holdsOf(scene(["nano", 0, 0], ["nano.sw_reset", 1, 1], ["board.sw_boot", 2, 2]))).toEqual([]);
  // Two rows, 20 mm apart, each a little uneven, and a keypad's keys after them in its own order.
  expect(holdsOf(scene(["pad.k1", 0, 90], ["pad.k2", 9, 90], ["near", 0, 0], ["right", 30, 21], ["left", 5, 20], ["nano.sw_reset", 1, 1]))).toEqual(["@left", "@right", "@near", "@pad.k1", "@pad.k2"]);
});

test("with more buttons it names the one it holds, and the arrows go round them", () => {
  const choose = vi.fn();
  const { at } = shown(frame({}), { hold: { ref: "@btn1", all: ["@btn1", "@btn2", "@btn3"], choose } });
  expect(at("hold-to-press")?.getAttribute("aria-label")).toBe("Hold to press btn1");
  act(() => at("hold-next")?.click());
  act(() => at("hold-previous")?.click());
  expect(choose.mock.calls).toEqual([["@btn2"], ["@btn3"]]);
});

test("while it is held it stays on its button, whatever is pressed on the board", () => {
  const all: readonly Ref[] = ["@btn1", "@btn2"];
  const choose = vi.fn();
  const { at, sent, hold } = shown(frame({}), { hold: { ref: "@btn1", all, choose } });
  pointer(at("hold-to-press"), "pointerdown");
  hold({ ref: "@btn2", all, choose });
  expect(at("hold-to-press")?.textContent).toBe("Hold to pressbtn1");
  act(() => at("hold-next")?.click());
  expect(choose).not.toHaveBeenCalled();
  pointer(at("hold-to-press"), "pointerup");
  expect(sent).toEqual([{ cmd: "press", ref: "@btn1" }, { cmd: "release", ref: "@btn1" }]);
  expect(at("hold-to-press")?.textContent).toBe("Hold to pressbtn2");
});

test("a new scene drops what it holds, and the lift sends nothing to that scene", () => {
  const old: Hold = { ref: "@btn3", all: ["@btn1", "@btn3"], choose: () => {} };
  for (const next of [{ ref: "@btn1", all: ["@btn1", "@btn2"], choose: () => {} }, null] as const) {
    const { at, sent, hold } = shown(frame({}), { hold: old });
    pointer(at("hold-to-press"), "pointerdown");
    expect(sent).toEqual([{ cmd: "press", ref: "@btn3" }]);
    const toNew: Command[] = [];
    hold(next, (command) => void toNew.push(command));
    if (next !== null) expect(at("hold-to-press")?.textContent).toBe("Hold to pressbtn1");
    act(() => void window.dispatchEvent(new PointerEvent("pointerup", { button: 0, pointerId: 1 })));
    expect(toNew).toEqual([]);
  }
});

test("a button that moves from under a still pointer stays held, and leaving it releases", () => {
  const { at, sent } = shown(frame({}), { hold: one });
  const send = (type: string, x: number, y: number) =>
    act(() => void at("hold-to-press")?.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, pointerId: 1, clientX: x, clientY: y })));
  send("pointerdown", 40, 20);
  // React hears `pointerout` for its `onPointerLeave`.
  send("pointerout", 40, 20);
  expect(sent).toEqual([{ cmd: "press", ref: "@btn1" }]);
  send("pointermove", 44, 20);
  send("pointerout", 90, 20);
  expect(sent).toEqual([{ cmd: "press", ref: "@btn1" }, { cmd: "release", ref: "@btn1" }]);
});
