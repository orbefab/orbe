// @vitest-environment happy-dom

import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test } from "vitest";
import type { FrameMessage, Reply, ToViewer } from "./protocol";
import type { SessionSource } from "./session";
import { shortWarning, Warnings } from "./warnings";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}

// React runs act() only when the test environment says so.
globalThis.IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;

afterEach(() => {
  act(() => root?.unmount());
  document.body.replaceChildren();
});

test("a rating's warning reads as one sentence with the part, what it reads and the limit", () => {
  for (const [message, short] of [
    ["led9.i averages 0.0541 A with a 10.2ms time constant while it is 0.0545 A, over its 0.03 A rating for 3.949s", "led9 averages 54.1 mA, over its 30 mA rating"],
    ["led9.p averages 0.118 W with a 10.2ms time constant, over its 0.075 W rating for 3.949s", "led9 averages 0.118 W, over its 0.075 W rating"],
    ["m1.i carries 1.2 A RMS with a 10 ms time constant, over its 0.8 A rating for 2ms", "m1 carries 1.2 A RMS, over its 0.8 A rating"],
    ["usb.i peaks at 0.6 A, over its 0.5 A rating for 2ms; this port still holds its voltage, but others may switch off", "usb peaks at 600 mA, over its 500 mA rating"],
    ["bat.i averages 2 A with a 1s time constant, beyond the 1 A load its sheet characterizes for 4s", "bat averages 2 A, beyond the 1 A load its sheet characterizes"],
    // A pin keeps its name, and a rating what makes it true.
    ["u1.VCC supply drops to 3.1 V over the chip's ground, below its 4.5 V minimum at 16 MHz for 2s", "u1.VCC supply drops to 3.1 V over the chip's ground, below its 4.5 V minimum at 16 MHz"],
    ["nano.A0 reaches 9 V over the chip's ground, outside its -0.5 V to 5.5 V rating for 1.2ms", "nano.A0 reaches 9 V over the chip's ground, outside its -0.5 V to 5.5 V rating"],
    ["bme1 sits at 110 degC, outside its -40 degC to 85 degC operating temperature for 2s", "bme1 sits at 110 degC, outside its -40 degC to 85 degC operating temperature"],
  ] as const) expect(shortWarning(message)).toBe(short);
});

test("a warning that is not a rating stays whole", () => {
  for (const message of [
    "nothing drives the gate q1.G for 2ms from 0s, and the 3 V the run shows there is not a real level",
    "reg.out regulator output can give 0.15 A at 5 V; the circuit asks for more, so it is giving 0.15 A and has dropped as low as 3.2 V for 2s",
  ]) expect(shortWarning(message)).toBe(message);
});

const BURNS = "led9.i averages 0.0541 A with a 10.2ms time constant, over its 0.03 A rating for 1s";
const HEATS = "led9.p averages 0.118 W with a 10.2ms time constant, over its 0.075 W rating for 1s";

test("the first warning opens the list, × makes it a number that alone follows new ones, and a press opens it again", async () => {
  const listeners = new Set<(message: ToViewer) => void>();
  const diagnostics: object[] = [
    { severity: "warning", message: BURNS },
    { severity: "warning", message: "the board's own", accepted: { by: "part" } },
    { severity: "warning", message: "over for now", data: { now: true } },
  ];
  const source: SessionSource = {
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    send: () => Promise.resolve({ ok: true, data: { diagnostics } } as unknown as Reply),
    close() {},
  };
  const Page = () => {
    const [small, setSmall] = useState(false);
    return (
      <Warnings height={600} setSmall={setSmall} small={small} source={source}>
        <span>clock</span>
      </Warnings>
    );
  };
  const host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  act(() => root?.render(<Page />));
  const at = (id: string) => host.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const lines = () => [...host.querySelectorAll<HTMLElement>("[data-testid=warning]")];
  const say = async (count: number, message: string) => {
    await act(async () => listeners.forEach((listener) => listener({ type: "frame", state: "paused", diagnostics: count, warning: { count, message } } as FrameMessage)));
    await act(() => new Promise<void>((done) => void setTimeout(done, 150)));
  };
  expect([at("warnings"), at("warnings-mark")]).toEqual([null, null]);
  await say(1, BURNS);
  expect(lines().map((line) => line.textContent)).toEqual(["!led9 averages 54.1 mA, over its 30 mA rating"]);
  act(() => lines()[0]?.click());
  expect(lines()[0]?.textContent).toBe(`!${BURNS}`);

  act(() => host.querySelector<HTMLElement>('[aria-label="Close Warnings"]')?.click());
  expect([at("warnings"), at("warnings-mark")?.textContent]).toEqual([null, "!1"]);
  diagnostics.push({ severity: "warning", message: HEATS });
  await say(2, HEATS);
  expect([at("warnings"), at("warnings-mark")?.textContent]).toEqual([null, "!2"]);
  await act(async () => at("warnings-mark")?.click());
  expect(at("warnings-mark")).toBeNull();
  expect(lines()).toHaveLength(2);
});
