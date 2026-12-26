// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test } from "vitest";
import { InputsBody } from "./inputs";
import type { Command, FrameMessage, Reply, SceneMessage, ToViewer } from "./protocol";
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

const SCENE = {
  world: [{ name: "light", unit: "lx", start: 300, min: 0, max: 100_000, scale: { kind: "log" } }],
  params: [{ ref: "@hall1.magnet", unit: "1", start: 0, bool: true }],
} as unknown as SceneMessage;

const frame = (light: number, magnet = 0): FrameMessage => ({ type: "frame", seq: 0, t_ps: 0, state: "paused", pins: [], led_a: [], switches: [], pixel_rgb: [], diagnostics: 0, world: [light], params: [magnet] });

/** The Inputs card over a session that takes every `set`, and shows it in the next frame. */
function inputs(light = 300) {
  const sent: Command[] = [];
  let listen: (message: ToViewer) => void = () => {};
  const source: SessionSource = {
    subscribe(listener) {
      listen = listener;
      listener(frame(light));
      return () => {};
    },
    send: () => new Promise(() => {}),
    close() {},
  };
  const send = (command: Command) => {
    sent.push(command);
    return Promise.resolve({ ok: true, data: {} } as Reply);
  };
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => root.render(<InputsBody scene={SCENE} send={send} source={source} />));
  const at = <T extends Element>(query: string): T => {
    const found = host.querySelector<T>(query);
    if (found === null) throw new Error(`no ${query}`);
    return found;
  };
  const slider = () => at<HTMLInputElement>("[data-testid=world-light-slider] input[type=range]");
  const press = async (key: string, count = 1) => {
    for (let k = 0; k < count; k += 1) await act(async () => void slider().dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true })));
  };
  const lift = async (key: string) => {
    await act(async () => void slider().dispatchEvent(new KeyboardEvent("keyup", { key, bubbles: true })));
  };
  const field = () => at<HTMLInputElement>("input[data-testid=world-light-value]").value;
  /** A frame with this much light. The card redraws ten times a second at most. */
  const show = (value: number) =>
    act(async () => {
      listen(frame(value));
      await new Promise((resolve) => setTimeout(resolve, 150));
    });
  return { sent, slider, press, lift, field, at, show };
}

test("the light's slider reaches 1 lx and 100,000 lx, a step at a time", async () => {
  const { sent, slider, press, lift, field } = inputs();
  await press("Home");
  expect(field()).toBe("0");
  await press("ArrowRight");
  expect(field()).toBe("1");
  expect(slider().getAttribute("aria-valuetext")).toBe("1 lx");
  await press("ArrowRight");
  expect(field()).toBe("2");
  await lift("ArrowRight");
  await press("End");
  expect(field()).toBe("100000");
  await lift("End");
  expect(sent).toEqual([
    { cmd: "set", quantity: "light", value: 2 },
    { cmd: "set", quantity: "light", value: 100_000 },
  ]);
});

test("a held key sends one set, when it comes up", async () => {
  const { sent, press, lift, field } = inputs();
  await press("ArrowRight", 3);
  expect(sent).toEqual([]);
  expect(field()).toBe("2000");
  await lift("ArrowRight");
  expect(sent).toEqual([{ cmd: "set", quantity: "light", value: 2000 }]);
});

test("a value between two steps reads as it is, and comes back when a drag ends where it began", async () => {
  const { sent, slider, press, lift, field, show } = inputs(437);
  expect(field()).toBe("437");
  expect(slider().getAttribute("aria-valuetext")).toBe("437 lx");
  await press("ArrowRight");
  expect(field()).toBe("1000");
  await press("ArrowLeft");
  await lift("ArrowLeft");
  expect(field()).toBe("437");
  expect(sent).toEqual([]);
  await show(80);
  expect(field()).toBe("80");
});

test("a switch says on or off and sends the other", async () => {
  const { sent, at } = inputs();
  const magnet = at<HTMLElement>("[data-testid=param-hall1-magnet]");
  expect(magnet.getAttribute("role")).toBe("switch");
  expect(magnet.getAttribute("aria-checked")).toBe("false");
  await act(async () => magnet.click());
  expect(sent).toEqual([{ cmd: "set", ref: "@hall1.magnet", value: true }]);
  expect(magnet.getAttribute("aria-checked")).toBe("true");
});
