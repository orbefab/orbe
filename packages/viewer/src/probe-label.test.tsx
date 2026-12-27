// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { ProbeLabel } from "./probe-label";
import type { Ref, SceneMessage } from "./protocol";
import type { Got } from "./readings";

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

const scene = {
  instances: [{ name: "trim", part: "trimmer", children: [] }],
  parts: { trimmer: { leads: { a: [1], wiper: [2], b: [3] }, labels: {} } },
} as unknown as SceneMessage;

function label(probe: Ref, got: Got, line: readonly number[] = []) {
  const [unpin, repin] = [vi.fn(), vi.fn()];
  const host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  act(() => root?.render(<ProbeLabel colour="#fff" place={() => {}} probe={probe} reads={{ got: new Map([[probe, got]]), trace: () => line }} repin={repin} scene={scene} unpin={unpin} />));
  return { host, unpin, repin, press: (name: string) => act(() => host.querySelector<HTMLElement>(name)?.click()) };
}

test("a label has its value, a press shows its trace with the low and the high, a second hides them, and × takes it away", () => {
  const { host, press, unpin } = label("@d2", { ok: true, kind: "pin", value: { v: 3.3 } }, [1.2, 5, 3.3]);
  expect(host.textContent).toBe("@d2 3.300 V");
  press("[aria-expanded]");
  expect(host.querySelector("polyline")).not.toBeNull();
  expect(host.querySelector("[data-testid=probe-trace]")?.textContent).toBe("low 1.200 Vhigh 5.000 V");
  press("[aria-expanded]");
  expect(host.textContent).toBe("@d2 3.300 V");
  press('[aria-label="Unpin @d2"]');
  expect(unpin).toHaveBeenCalledOnce();
});

test("a part with no single reading offers its pins, and one takes the probe", () => {
  const { host, press, repin } = label("@trim", { ok: false, message: "no reading of its own", hint: "" });
  expect(host.textContent).toBe("@trim pick a pin");
  press("[aria-expanded]");
  press('[aria-label="Probe @trim.wiper"]');
  expect(repin).toHaveBeenCalledWith("@trim.wiper");
});
