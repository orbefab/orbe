// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import type { Ref, SceneMessage, TestedMessage } from "./protocol";
import { ago, TestBody, type Tested, TestedStatus, TestedWord } from "./tested";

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

function render(node: React.ReactNode): HTMLElement {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  act(() => root.render(node));
  return host;
}

const scene = { type: "scene", parts: { p: {} }, instances: [{ name: "led1", part: "p", children: [] }, { name: "nano", part: "p", children: [] }] } as unknown as SceneMessage;
const message = (more: Partial<TestedMessage>): TestedMessage => ({ type: "tested", state: "clean", label: "tested", ...more });

function card(tested: Tested, pointed: Ref | null = null) {
  const point = vi.fn<(ref: Ref | null) => void>();
  const host = render(<TestBody point={point} pointed={pointed} scene={scene} tested={tested} />);
  return { host, point, parts: () => [...host.querySelectorAll<HTMLElement>("[data-testid=test-part]")] };
}

test("counts the time since a run in the largest unit that fits", () => {
  const at = 1_000_000;
  const after = (seconds: number) => ago(at, at + seconds);
  // A clock that went back reads as now.
  expect([-30, 0, 59].map(after)).toEqual(["just now", "just now", "just now"]);
  expect([60, 119, 3599].map(after)).toEqual(["1 min ago", "1 min ago", "59 min ago"]);
  expect([3600, 7200, 86_399].map(after)).toEqual(["1 hour ago", "2 hours ago", "23 hours ago"]);
  expect([86_400, 200_000].map(after)).toEqual(["1 day ago", "2 days ago"]);
});

test("the word is a button that says the state, red only when something is wrong", () => {
  const press = vi.fn<() => void>();
  const word = (tested: Tested, open = false) => render(<TestedWord onPress={press} open={open} tested={tested} />).querySelector("button") as HTMLButtonElement;
  const clean = word(message({}));
  expect(clean.textContent).toBe("Last test: tested");
  expect(clean.querySelector("svg")).not.toBeNull();
  expect(clean.getAttribute("aria-expanded")).toBe("false");
  act(() => clean.click());
  expect(press).toHaveBeenCalledTimes(1);
  expect(word(message({}), true).getAttribute("aria-expanded")).toBe("true");
  const red = (tested: Tested) => word(tested).className.includes("text-orbe-bad");
  expect(red(message({ state: "problems", label: "1 of 3 tests failed" }))).toBe(true);
  for (const state of ["clean", "noted", "unchecked", "out_of_date", "untested"] as const) {
    expect(red(message({ state })), state).toBe(false);
    // Only a clean result has the check mark.
    expect(word(message({ state })).querySelector("svg") !== null, state).toBe(state === "clean");
  }
  expect(word("reading").textContent).toBe("Last test: …");
  const says = (tested: Tested | null) => render(<TestedStatus tested={tested} />).querySelector("[role=status]")?.textContent;
  expect(says(message({ state: "out_of_date", label: "changed since the test" }))).toBe("Last test: changed since the test");
  expect(says("reading")).toBe("");
  expect(says(null)).toBe("");
});

test("a press on a part's name points at it, and a second press lets it go", () => {
  const led = { ref: "@led1", name: "led1" } as const;
  const light = { ref: "@nano.led_l", name: "nano.led_l" } as const;
  const gone = { ref: "@old", name: "old" } as const;
  const tested = message({ state: "unchecked", label: "3 parts not checked", never_checked: [led, light, gone] });
  const { host, parts, point } = card(tested, "@nano.led_l");
  expect(parts().map((each) => [each.textContent, each.getAttribute("aria-pressed")])).toEqual([
    ["led1", "false"],
    ["nano.led_l", "true"],
  ]);
  // A name with no part in this scene is only text.
  expect(host.textContent).toContain("old");
  act(() => parts()[0]?.click());
  expect(point).toHaveBeenLastCalledWith("@led1");
  act(() => parts()[1]?.click());
  expect(point).toHaveBeenLastCalledWith(null);
});

test("each test says how it ended, and a problem no line caught shows under the test that saw it", () => {
  const led = { ref: "@led1", name: "led1" } as const;
  const { host, point } = card(
    message({
      state: "problems",
      label: "2 of 4 tests failed",
      tests: [
        { file: "tests/a.test", outcome: "failed", line: 5, command: "expect @led1 lit", reason: "At 50ms: led1 off, not `lit`" },
        { file: "tests/hold.test", about: "Holds the button.", outcome: "failed", problems: [{ code: "rating.current", message: "led1 takes 40 mA", refs: [led] }] },
        { file: "tests/slow.test", outcome: "timed_out", line: 2, command: "step 9s" },
        { file: "tests/ok.test", outcome: "passed" },
        { file: "tests/more/late.test", about: "Prints `ready`.", outcome: "not_run" },
      ],
    }),
  );
  const rows = [...host.querySelectorAll("[data-testid=test-row]")].map((row) => [row.getAttribute("data-outcome"), row.textContent]);
  expect(rows).toEqual([
    ["failed", "Failed: a.testFailed at line 5: expect @led1 litAt 50ms: led1 off, not lit"],
    ["failed", "Failed: hold.testHolds the button.led1 takes 40 mArating.currentled1"],
    ["timed_out", "Timed out: slow.testTimed out at line 2: step 9s"],
    ["passed", "Passed: ok.test"],
    ["not_run", "more/late.testPrints ready.Not run this time"],
  ]);
  expect([...host.querySelectorAll("code")].map((code) => code.textContent)).toEqual(["expect @led1 lit", "lit", "step 9s", "ready"]);
  act(() => host.querySelector<HTMLElement>("[data-testid=test-part]")?.click());
  expect(point).toHaveBeenLastCalledWith("@led1");
});

test("a result that no longer holds gives its reason and the next step, with commands as code", () => {
  const { host } = card(message({ state: "out_of_date", label: "changed since the test", why: "Changed since the last test: the sketch.", next: "Build the sketch, then run `orbe open` and `orbe test`." }));
  expect(host.textContent).toBe("Changed since the last test: the sketch.Build the sketch, then run orbe open and orbe test.");
  expect([...host.querySelectorAll("code")].map((code) => code.textContent)).toEqual(["orbe open", "orbe test"]);
});

test("the card lists only what the run gave", () => {
  const titles = (tested: Tested) => [...card(tested).host.querySelectorAll("h3")].map((title) => title.textContent);
  expect(titles(message({ at_s: 1, tests: [{ file: "tests/a.test", outcome: "passed" }] }))).toEqual([]);
  const led = { ref: "@led1", name: "led1" } as const;
  const warning = { code: "margin.current", message: "check it", refs: [] };
  expect(
    titles(
      message({
        state: "unchecked",
        label: "led1 not checked",
        never_checked: [led],
        not_checked: ["nano never started its sketch"],
        bench: [warning],
        accepted: [{ code: "rating.voltage on lcd.VCC", message: "lcd.VCC is at 5 V", refs: [], why: "It takes it." }],
        expected: [warning],
        edited: ["led-5mm 1.0.2"],
        not_driven: [led],
      }),
    ),
  ).toEqual(["Never checked", "orbe could not check", "Check on the bench", "Accepted in the scene", "Expected by a test", "Changed since the catalog published them", "No test drove"]);
});

test("the card says which warning the scene accepts, and why", () => {
  const accepted = [{ code: "rating.voltage on lcd.VCC", message: "lcd.VCC is at 5 V", refs: [{ ref: "@led1", name: "led1" }], why: "The maker says it takes 5 V." }] as const;
  const { host, parts } = card(message({ state: "noted", label: "tested, with notes", accepted }));
  const list = host.querySelector("[aria-label='Accepted in the scene']");
  expect(list?.textContent).toBe("Accepted in the scenelcd.VCC is at 5 Vrating.voltage on lcd.VCCReason given: The maker says it takes 5 V.led1");
  expect(parts()).toHaveLength(1);
});
