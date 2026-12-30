// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { Inputs, inputsOf } from "./inputs";
import type { Command, FrameMessage, LiveParam, Ref, Reply, SceneMessage, ToViewer } from "./protocol";
import type { SessionSource } from "./session";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}

// React runs act() only when the test environment says so.
globalThis.IS_REACT_ACT_ENVIRONMENT = true;

const roots: Root[] = [];

afterEach(() => {
  vi.useRealTimers();
  for (const root of roots) act(() => root.unmount());
  roots.length = 0;
  document.body.replaceChildren();
});

type Turn = SceneMessage["built"]["turns"][number];
const position = (ref: string): LiveParam => ({ ref: ref as Ref, unit: "1", above: 0, below: 1, start: 0.5, step: 0.01 });
const warmth = (ref: string): LiveParam => ({ ref: ref as Ref, unit: "1", min: 0, max: 50, start: 20, step: 0.5 });
const axis = (ref: string, unit: string, start = 0): LiveParam => ({ ref: ref as Ref, unit, min: -250, max: 250, start });
const LIGHT = { name: "light", unit: "lx", start: 300, min: 0, max: 100_000, scale: { kind: "log" } };
const AIR = [{ name: "temperature", unit: "°C", start: 25, min: -40, max: 85, scale: { kind: "linear", step: 0.5 } }];

function sceneOf({ world = [], params = [], turns = [], switches = [] }: { world?: unknown[]; params?: LiveParam[]; turns?: Partial<Turn>[]; switches?: string[] }): SceneMessage {
  // The buttons stand from left to right.
  const instances = switches.map((ref, k) => ({ path: ref.slice(1), pressable: true, matrix: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 10 * k, 0, 0, 1] }));
  return { world, params, built: { instances, turns }, channels: { switches } } as unknown as SceneMessage;
}
const named = (scene: Parameters<typeof sceneOf>[0]) => inputsOf(sceneOf(scene)).map(({ name }) => name);

test("one of a kind is called after what it is, and two after their parts", () => {
  const turns = [{ channel: 0, instance: 0, node: "shaft" }, { channel: 1, instance: 1, node: "shaft" }];
  expect(named({ params: [position("@pot1.position")], turns: turns.slice(0, 1), switches: ["@btn1"] })).toEqual(["Knob", "Button"]);
  expect(named({ params: [position("@left.position"), position("@right.position")], turns, switches: ["@go", "@stop"] })).toEqual(["left", "right", "go", "stop"]);
  const both = (part: string) => ["temperature", "humidity"].map((name) => warmth(`@${part}.${name}`));
  expect(named({ params: both("inside") })).toEqual(["Temperature", "Humidity"]);
  expect(named({ params: [...both("inside"), ...both("outside")] })).toEqual(["inside temperature", "inside humidity", "outside temperature", "outside humidity"]);
});

test("the keys of one part share a line, and the two ways of a stick do", () => {
  const [stick, button, keys] = inputsOf(
    sceneOf({
      params: [position("@joy.x.position"), position("@joy.y.position")],
      turns: [{ channel: 0, instance: 0, node: "cap", spring: true }, { channel: 1, instance: 0, node: "cap", spring: true }],
      switches: ["@pad.k1", "@pad.khash", "@btn"],
    }),
  );
  expect([stick?.name, stick?.settings?.map(({ channel, rest }) => [channel, rest])]).toEqual(["Stick", [[0, 0.5], [1, 0.5]]]);
  expect([keys?.name, keys?.keys]).toEqual(["Keys", ["@pad.k1", "@pad.khash"]]);
  expect(button?.name).toBe("Button");
});

test("a 21-key remote shows printed key labels in three compact columns without changing a 16-key pad", () => {
  const keys = [
    ["@remote.ch_minus", "CH-"],
    ["@remote.ch", "CH"],
    ["@remote.ch_plus", "CH+"],
    ["@remote.prev", "|<<"],
    ["@remote.next", ">>|"],
    ["@remote.play", ">||"],
    ["@remote.minus", "-"],
    ["@remote.plus", "+"],
    ["@remote.eq", "EQ"],
    ["@remote.k0", "0"],
    ["@remote.k100", "100+"],
    ["@remote.k200", "200+"],
    ["@remote.k1", "1"],
    ["@remote.k2", "2"],
    ["@remote.k3", "3"],
    ["@remote.k4", "4"],
    ["@remote.k5", "5"],
    ["@remote.k6", "6"],
    ["@remote.k7", "7"],
    ["@remote.k8", "8"],
    ["@remote.k9", "9"],
  ] as const;
  const instances = keys.map(([ref, label], k) => ({
    path: ref.slice(1),
    label,
    pressable: true,
    matrix: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 10 * (k % 3), -10 * Math.floor(k / 3), 0, 1],
  }));
  const scene = {
    world: [],
    params: [],
    built: { instances, turns: [] },
    channels: { switches: keys.map(([ref]) => ref) },
  } as unknown as SceneMessage;
  const frame: FrameMessage = {
    type: "frame",
    seq: 0,
    t_ps: 0,
    state: "playing",
    pins: [],
    led_a: [],
    switches: keys.map(() => 0 as const),
    pixel_rgb: [],
    diagnostics: 0,
    params: [],
    world: [],
  };
  const source: SessionSource = {
    subscribe(listener) {
      listener(frame);
      return () => {};
    },
    send: () => new Promise(() => {}),
    close() {},
  };
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() =>
    root.render(
      <Inputs
        inputs={inputsOf(scene)}
        now={{ current: frame }}
        onClose={vi.fn()}
        scene={scene}
        send={() => Promise.resolve({ ok: true, data: {} } as Reply)}
        source={source}
      />,
    ),
  );
  const grid = host.querySelector<HTMLElement>("[data-testid=input] .grid");
  expect(grid?.className).toContain("grid-cols-3");
  expect(grid?.className).toContain("gap-0.5");
  const btns = [...host.querySelectorAll<HTMLElement>("[data-testid=inputs] button")];
  expect(btns[0]?.className).toContain("h-8");
  expect(btns.map((b) => b.textContent).slice(0, 9)).toEqual(["CH-", "CH", "CH+", "|<<", ">>|", ">||", "-", "+", "EQ"]);
  expect(btns).toHaveLength(21);
});

test("a chip that feels gravity has one Lean, and the air stands last", () => {
  const params = [
    ...["x", "y", "z"].map((way) => axis(`@imu1.accel_${way}`, "g", way === "z" ? 1 : 0)),
    ...["x", "y", "z"].map((way) => axis(`@imu1.gyro_${way}`, "deg/s")),
    position("@pot1.position"),
  ];
  expect(named({ params, world: [...AIR, LIGHT], turns: [{ channel: 6, instance: 0, node: "shaft" }] })).toEqual(["Light", "Knob", "Lean", "Temperature"]);
});

test("a circuit with nothing to change has no inputs", () => {
  expect(named({})).toEqual([]);
});

/** The list over a session that takes every `set`. */
function shown({ params = [position("@pot1.position")], start = [0.5], world = [], light = [], switches = [] }: { params?: LiveParam[]; start?: number[]; world?: unknown[]; light?: number[]; switches?: string[] }) {
  const sent: Command[] = [];
  const frame: FrameMessage = { type: "frame", seq: 0, t_ps: 0, state: "playing", pins: [], led_a: [], switches: switches.map(() => 0 as const), pixel_rgb: [], diagnostics: 0, params: start, world: light };
  let listen: (message: ToViewer) => void = () => {};
  const source: SessionSource = {
    subscribe(listener) {
      listen = listener;
      listener(frame);
      return () => {};
    },
    send: () => new Promise(() => {}),
    close() {},
  };
  const send = (command: Command) => {
    sent.push(command);
    return Promise.resolve({ ok: true, data: {} } as Reply);
  };
  const onClose = vi.fn();
  const scene = sceneOf({ params, world, switches });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => root.render(<Inputs inputs={inputsOf(scene)} now={{ current: frame }} onClose={onClose} scene={scene} send={send} source={source} />));
  const all = (query: string) => [...host.querySelectorAll<HTMLElement>(query)];
  const wait = (ms: number) => act(() => new Promise<void>((done) => void setTimeout(done, ms)));
  return {
    sent,
    onClose,
    all,
    value: () => all("[data-testid$=-value]")[0]?.textContent,
    buttons: () => all("[data-testid=inputs] button"),
    key: (key: string) => act(async () => void all("input[type=range]")[0]?.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }))),
    wait,
    /** The list draws a frame ten times a second at most. */
    show: async (next: Partial<FrameMessage>) => {
      act(() => listen({ ...frame, ...next }));
      await wait(150);
    },
  };
}

/** A pointer's event, made `at` ms on the page's clock. */
const pointer = (target: HTMLElement | undefined, type: string, pointerId: number, at = 0) => {
  const event = new PointerEvent(type, { bubbles: true, button: 0, pointerId });
  Object.defineProperty(event, "timeStamp", { value: at });
  act(() => void target?.dispatchEvent(event));
};

test("two buttons are held at once, each by its own finger", () => {
  const { sent, buttons } = shown({ switches: ["@red", "@blue"] });
  const [red, blue] = buttons();
  pointer(red, "pointerdown", 1);
  pointer(blue, "pointerdown", 2);
  pointer(red, "pointerup", 1, 100);
  pointer(blue, "pointerup", 2, 100);
  expect(sent).toEqual([{ cmd: "press", ref: "@red" }, { cmd: "press", ref: "@blue" }, { cmd: "release", ref: "@red" }, { cmd: "release", ref: "@blue" }]);
});

test("a second finger moves a slider while the first holds a button", async () => {
  const { sent, buttons, all, wait } = shown({ switches: ["@red"] });
  pointer(buttons()[0], "pointerdown", 1);
  const track = all("[data-testid=input] .cursor-pointer")[0] as HTMLElement;
  for (const each of [track, ...track.querySelectorAll<HTMLElement>("*")]) each.getBoundingClientRect = () => new DOMRect(0, 0, 200, 20);
  act(() => void track.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 2, pointerType: "touch", isPrimary: false, clientX: 190, clientY: 10 })));
  await wait(60);
  expect(sent.map(({ cmd }) => cmd)).toEqual(["press", "set"]);
});

test("a button pressed in the picture shows it in the list", async () => {
  const { show, buttons } = shown({ switches: ["@red", "@blue"] });
  const before = buttons().map(({ className }) => className);
  await show({ switches: [0, 1] });
  expect(buttons().map(({ className }, k) => className === before[k])).toEqual([true, false]);
});

test("an arrow key moves a slider one step at once, and Escape asks to close", async () => {
  const { all, sent, key, value, onClose } = shown({});
  expect(all("input[type=range]")[0]?.getAttribute("aria-label")).toBe("Position");
  await key("ArrowRight");
  expect(sent).toEqual([{ cmd: "set", ref: "@pot1.position", value: 0.51 }]);
  expect(value()).toBe("51 %");
  await key("Escape");
  expect(onClose).toHaveBeenCalledOnce();
});

test("a slider that moves on sends its newest value, one at a time", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const { sent, key } = shown({});
  await key("ArrowRight");
  await key("ArrowRight");
  await key("ArrowRight");
  await act(() => vi.advanceTimersByTimeAsync(120));
  expect(sent.map((command) => "value" in command && command.value)).toEqual([0.51, 0.53]);
});

test("a value between two steps reads as it is, and follows the session", async () => {
  const { all, value, show } = shown({ params: [], start: [], world: [LIGHT], light: [437] });
  expect([value(), all("input[type=range]")[0]?.getAttribute("aria-valuetext")]).toEqual(["437 lx", "437 lx"]);
  await show({ world: [80] });
  expect(value()).toBe("80 lx");
});

test("a switch says on or off and sends the other", async () => {
  const { sent, all, value } = shown({ params: [{ ref: "@hall1.magnet", unit: "1", start: 0, bool: true }], start: [0] });
  const magnet = all("[role=switch]")[0];
  expect([magnet?.getAttribute("aria-label"), magnet?.getAttribute("aria-checked"), value()]).toEqual(["Magnet", "false", "off"]);
  await act(async () => magnet?.click());
  expect(sent).toEqual([{ cmd: "set", ref: "@hall1.magnet", value: true }]);
  expect([magnet?.getAttribute("aria-checked"), value()]).toEqual(["true", "on"]);
});

test("a line that changed has a Reset of its own, which puts back just that line", async () => {
  const { sent, all, show } = shown({ params: [position("@pot1.position"), position("@pot2.position")], start: [0.5, 0.5], world: [LIGHT], light: [300], switches: ["@red"] });
  const resets = () => all("[data-testid=input-reset]").map((button) => button.getAttribute("aria-label"));
  expect(resets()).toEqual([]);
  await show({ params: [0.5, 0.8], world: [500], switches: [1] });
  expect(resets()).toEqual(["Reset Light", "Reset pot2"]);
  act(() => all("[data-testid=input-reset]")[1]?.click());
  expect(sent).toEqual([{ cmd: "set", ref: "@pot2.position", value: 0.5 }]);
  // The keyboard's click leaves the focus in the line.
  expect(document.activeElement?.getAttribute("aria-label")).toBe("pot2");
  await show({ world: [500] });
  expect(resets()).toEqual(["Reset Light"]);
});

test("one Reset puts back both ways of a lean", async () => {
  const start = [0, 0, 1];
  const { sent, all, show } = shown({ params: ["x", "y", "z"].map((way, k) => axis(`@imu1.accel_${way}`, "g", start[k])), start });
  await show({ state: "paused", params: [-0.5, 0.5, 0.7] });
  expect(all("[data-testid=input-reset]").map((button) => button.getAttribute("aria-label"))).toEqual(["Reset Lean"]);
  await act(async () => all("[data-testid=input-reset]")[0]?.click());
  expect(sent.map((command) => "value" in command && command.value)).toEqual(start);
});

test("a session that stopped leaves the values to read and nothing to press", async () => {
  const { all, buttons, show, value } = shown({ switches: ["@red"] });
  await show({ state: "stopped", params: [0.7] });
  expect([value(), buttons(), all("[data-testid=input-reset]")]).toEqual(["70 %", [], []]);
  expect(all("[data-testid=inputs-off]")[0]?.textContent).toBe("The session stopped, so every input stays where it is.");
});
