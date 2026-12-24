// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { defaultDesk } from "./desk";
import { ChipRow } from "./desk-view";
import type { Ref, SceneMessage, TestedMessage } from "./protocol";
import { ago, TestBody, type Tested, TestedStatus } from "./tested";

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
const message = (more: Partial<TestedMessage>): TestedMessage => ({ type: "tested", state: "clean", label: "clean", ...more });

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

test("the chip says the state in the verdict's words, and a screen reader hears it", () => {
  const chip = (tested: Tested) => {
    const host = render(<ChipRow cards={["test"]} desk={defaultDesk("cli")} dispatch={() => {}} folds={new Set()} phone={false} tested={tested} unread={{}} />);
    return host.querySelector("[data-testid=chip-test]");
  };
  expect(chip(message({}))?.textContent).toBe("Testclean");
  expect(chip(message({ state: "unchecked", label: "led1 never checked" }))?.textContent).toBe("Testled1 never checked");
  expect(chip(message({ state: "problems", label: "2 problems" }))?.querySelector("[data-state=problems]")).not.toBeNull();
  expect(chip("reading")?.textContent).toBe("Test…");
  const says = (tested: Tested | null) => render(<TestedStatus tested={tested} />).querySelector("[role=status]")?.textContent;
  expect(says(message({ state: "out_of_date", label: "out of date" }))).toBe("Last test: out of date");
  expect(says("reading")).toBe("");
  expect(says(null)).toBe("");
});

test("a press on a part's name points at it, and a second press lets it go", () => {
  const led = { ref: "@led1", name: "led1" } as const;
  const light = { ref: "@nano.led_l", name: "nano.led_l" } as const;
  const gone = { ref: "@old", name: "old" } as const;
  const tested = message({ state: "unchecked", label: "3 parts never checked", never_checked: [led, light, gone] });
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

test("the card lists only what the run gave", () => {
  const titles = (tested: Tested) => [...card(tested).host.querySelectorAll("h3")].map((title) => title.textContent);
  expect(titles(message({ at_s: 1 }))).toEqual([]);
  expect(
    titles(
      message({
        state: "problems",
        label: "1 problem",
        problems: [{ code: "rating.current", message: "led1 takes 40 mA", refs: [{ ref: "@led1", name: "led1" }] }],
        failed: ["tests/a.test:3: expect @led1 lit"],
        not_run: ["tests/b.test"],
        not_checked: ["nano never started its sketch"],
        bench: [{ code: "margin.current", message: "check it", refs: [] }],
        accepted: [{ code: "rating.voltage on lcd.VCC", message: "lcd.VCC is at 5 V", refs: [], why: "It takes it." }],
        not_driven: [{ ref: "@led1", name: "led1" }],
      }),
    ),
  ).toEqual(["Problems", "Failed at", "Tests not run", "orbe could not check", "Check on the bench", "Accepted in the scene", "No test drove"]);
});

test("the card gives the one next step the session names", () => {
  const next = "Build the sketch, then run `orbe open` and `orbe test`.";
  const stale = card(message({ state: "out_of_date", label: "sketch not built", why: "The sketch changed after `build/button.ino.hex` was built.", next }));
  expect(stale.host.textContent).toContain("The sketch changed after `build/button.ino.hex` was built.");
  expect(stale.host.querySelector("[data-testid=test-next]")?.textContent).toBe(next);
  expect(stale.host.textContent?.match(/Run |run /g)).toHaveLength(1);
  expect(card(message({})).host.querySelector("[data-testid=test-next]")).toBeNull();
});

test("the card says which warning the scene accepts, and why", () => {
  const accepted = [{ code: "rating.voltage on lcd.VCC", message: "lcd.VCC is at 5 V", refs: [{ ref: "@led1", name: "led1" }], why: "The maker says it takes 5 V." }] as const;
  const { host, parts } = card(message({ state: "noted", label: "1 accepted in the scene", accepted }));
  const list = host.querySelector("[aria-label='Accepted in the scene']");
  expect(list?.textContent).toBe("Accepted in the scenelcd.VCC is at 5 Vrating.voltage on lcd.VCCReason given: The maker says it takes 5 V.led1");
  expect(parts()).toHaveLength(1);
});
