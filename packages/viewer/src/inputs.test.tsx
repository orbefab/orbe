// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { calledIn, Inputs, inputsOf } from "./inputs";
import type { Command, FrameMessage, LiveParam, Ref, SceneMessage, ToViewer } from "./protocol";
import { Room } from "./room";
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

const knob = (ref: Ref): LiveParam => ({ ref, unit: "1", above: 0, below: 1, start: 0.5, step: 0.01 });
const scene = (more: Partial<SceneMessage>) => more as SceneMessage;
const BENCH = { reaches: [], arc: null, tilts: [] };
const named = (more: Partial<SceneMessage>, holds: readonly Ref[] = []) => inputsOf(scene(more), BENCH, [], holds).map(({ name }) => name);

test("one of a kind is called after what it is, and two have their names in the scene", () => {
  expect(named({ params: [knob("@pot1.position")] }, ["@btn1"])).toEqual(["Knob", "Button"]);
  expect(named({ params: [knob("@left.position"), knob("@right.position")] }, ["@go", "@stop"])).toEqual(["left", "right", "go", "stop"]);
  const air = (part: string) => ["temperature", "humidity"].map((name): LiveParam => ({ ref: `@${part}.${name}`, unit: "1", min: 0, max: 50, start: 20, step: 0.5 }));
  expect(named({ params: air("inside") })).toEqual(["Temperature", "Humidity"]);
  expect(named({ params: [...air("inside"), ...air("outside")] })).toEqual(["inside temperature", "inside humidity", "outside temperature", "outside humidity"]);
});

test("the keys of one part share a line, and the picture calls each as the list does", () => {
  const inputs = inputsOf(scene({}), BENCH, [], ["@pad.k1", "@pad.khash", "@btn"]);
  expect(inputs.map(({ name }) => name)).toEqual(["Keys", "Button"]);
  expect([calledIn(inputs, "@pad.khash"), calledIn(inputs, "@btn"), calledIn(inputs, "@nano")]).toEqual(["Keys #", "Button", null]);
});

test("a circuit with nothing to change has no inputs", () => {
  expect(named({ world: [], params: [] })).toEqual([]);
});

function shown() {
  const sent: Command[] = [];
  const frame: FrameMessage = { type: "frame", seq: 0, t_ps: 0, state: "playing", pins: [], led_a: [], switches: [0, 0], pixel_rgb: [], diagnostics: 0, params: [0.5] };
  let next: (message: ToViewer) => void = () => {};
  const source: SessionSource = {
    subscribe(listener) {
      next = listener;
      listener(frame);
      return () => {};
    },
    send: () => new Promise(() => {}),
    close() {},
  };
  const onEscape = vi.fn();
  const room = new Room();
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  const send = (command: Command) => {
    sent.push(command);
    return Promise.resolve(null);
  };
  const inputs = inputsOf(scene({ params: [knob("@pot1.position")] }), room, [], ["@red", "@blue"]);
  act(() => root.render(<Inputs fades inputs={inputs} onEscape={onEscape} room={room} send={send} source={source} switches={["@red", "@blue"]} />));
  return { host, sent, onEscape, press: (switches: FrameMessage["switches"]) =>
      act(async () => {
        next({ ...frame, switches });
        // The list draws a frame ten times a second.
        await new Promise((done) => setTimeout(done, 120));
      }), buttons: () => [...host.querySelectorAll<HTMLElement>("button")] };
}

const pointer = (target: HTMLElement | undefined, type: string, pointerId: number) => act(() => void target?.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, pointerId })));

test("two buttons are held at once, each by its own finger", () => {
  const { sent, buttons } = shown();
  const [red, blue] = buttons();
  pointer(red, "pointerdown", 1);
  pointer(blue, "pointerdown", 2);
  pointer(red, "pointerup", 1);
  pointer(blue, "pointerup", 2);
  expect(sent).toEqual([{ cmd: "press", ref: "@red" }, { cmd: "press", ref: "@blue" }, { cmd: "release", ref: "@red" }, { cmd: "release", ref: "@blue" }]);
});

test("a button pressed in the picture shows it in the list", async () => {
  const { press, buttons } = shown();
  const before = buttons()[1]?.className;
  await press([0, 1]);
  expect(buttons()[1]?.className).not.toBe(before);
});

test("an arrow key moves a slider one step, and Escape asks to close", () => {
  const { host, sent, onEscape } = shown();
  const slider = host.querySelector<HTMLInputElement>("input[type=range], [role=slider]");
  expect(slider?.getAttribute("aria-label") ?? "").toBe("Knob");
  act(() => void slider?.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true })));
  expect(sent).toEqual([{ cmd: "set", ref: "@pot1.position", value: 0.51 }]);
  act(() => void slider?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
  expect(onEscape).toHaveBeenCalledOnce();
});
