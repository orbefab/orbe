// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { holdOf, openWarnings, PlayBar } from "./play-bar";
import type { BuiltInstance, Command, FrameMessage, SceneMessage, ToViewer } from "./protocol";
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

function shown(first: FrameMessage, props: Partial<Parameters<typeof PlayBar>[0]> = {}) {
  const sent: Command[] = [];
  const onWarning = vi.fn();
  const source: SessionSource = {
    subscribe(listener: (message: ToViewer) => void) {
      listener(first);
      return () => {};
    },
    send: () => new Promise(() => {}),
    close() {},
  };
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => root.render(<PlayBar hold={null} nodeRef={() => {}} onWarning={onWarning} project={undefined} send={(command) => void sent.push(command)} source={source} waiting={null} {...props} />));
  return { at: (id: string) => host.querySelector<HTMLElement>(`[data-testid="${id}"]`), sent, onWarning };
}

const burning = { count: 2, message: "led1.i averages 54 mA, over its 30 mA rating", ref: "@led1.i" } as const;

test("the newest warning shows under Play, with how many more there are, and a click on it opens them", () => {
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

test("a press while paused says what to press, and the note goes once time runs", () => {
  expect(shown(frame({}), { waiting: 0 }).at("paused-press")?.textContent).toBe("Paused. Press Play first.");
  expect(shown(frame({})).at("paused-press")).toBeNull();
  expect(shown(frame({ state: "playing" }), { waiting: 0 }).at("paused-press")).toBeNull();
  // A step so short that no frame of it says "playing" still moved time.
  expect(shown(frame({ t_ps: 1_000_000 }), { waiting: 0 }).at("paused-press")).toBeNull();
});

test("the project's name shows, and a scene with no folder shows none", () => {
  expect(shown(frame({}), { project: "night-light" }).at("project")?.textContent).toBe("night-light");
  expect(shown(frame({})).at("project")).toBeNull();
});

test("Hold to press presses its part while held and releases it after", () => {
  const { at, sent } = shown(frame({}), { hold: { ref: "@btn1", named: false } });
  const hold = at("hold-to-press");
  expect(hold?.textContent).toBe("Hold to press");
  act(() => void hold?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerId: 1 })));
  expect(sent).toEqual([{ cmd: "press", ref: "@btn1" }]);
  act(() => void hold?.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, button: 0, pointerId: 1 })));
  expect(sent).toEqual([{ cmd: "press", ref: "@btn1" }, { cmd: "release", ref: "@btn1" }]);
});

test("Hold to press drives the scene's own first button, and never a board's reset", () => {
  const scene = (...paths: string[]) => ({ built: { instances: paths.map((path) => ({ path, pressable: path !== "nano" }) as BuiltInstance) } }) as unknown as SceneMessage;
  expect(holdOf(scene("nano", "nano.sw_reset"))).toBeNull();
  expect(holdOf(scene("nano", "nano.sw_reset", "btn1"))).toEqual({ ref: "@btn1", named: false });
  expect(holdOf(scene("btn1", "btn2"))).toEqual({ ref: "@btn1", named: true });
});
