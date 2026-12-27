// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import type { Ref, SceneMessage, TestedMessage } from "./protocol";
import { TestBody, TestedStatus, TestedWord } from "./tested";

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
const message = (more: Partial<TestedMessage>): TestedMessage => ({ type: "tested", state: "tested", label: "2 tests passed", ...more });

function card(tested: TestedMessage, pointed: Ref | null = null) {
  const point = vi.fn<(ref: Ref | null) => void>();
  const host = render(<TestBody point={point} pointed={pointed} scene={scene} tested={tested} />);
  return { host, point, parts: () => [...host.querySelectorAll<HTMLElement>("[data-testid=test-part]")] };
}

test("the word is a button that says the state, red only when something is wrong", () => {
  const press = vi.fn<() => void>();
  const word = (tested: TestedMessage) => render(<TestedWord onPress={press} open={false} tested={tested} />).querySelector("button") as HTMLButtonElement;
  const clean = word(message({}));
  expect(clean.textContent).toBe("Last test: 2 tests passed");
  expect(clean.getAttribute("aria-expanded")).toBe("false");
  act(() => clean.click());
  expect(press).toHaveBeenCalledTimes(1);
  for (const state of ["tested", "failed", "unsure"] as const) {
    const said = word(message({ state }));
    expect(said.className.includes("text-orbe-bad"), state).toBe(state === "failed");
    expect(said.querySelector("svg") !== null, state).toBe(state === "tested");
  }
  const says = (tested: TestedMessage | null) => render(<TestedStatus tested={tested} />).querySelector("[role=status]")?.textContent;
  expect(says(message({}))).toBe("Last test: 2 tests passed");
  expect(says(null)).toBe("");
});

test("a press on a part's name points at it, and a second press lets it go", () => {
  const { host, parts, point } = card(message({ state: "unsure", never_checked: ["led1", "nano", "old (2 of its 3 outputs)"] }), "@nano");
  expect(parts().map((each) => [each.textContent, each.getAttribute("aria-pressed")])).toEqual([
    ["led1", "false"],
    ["nano", "true"],
  ]);
  // A name with no part in this scene is only text.
  expect(host.textContent).toContain("old (2 of its 3 outputs)");
  act(() => parts()[0]?.click());
  expect(point).toHaveBeenLastCalledWith("@led1");
  act(() => parts()[1]?.click());
  expect(point).toHaveBeenLastCalledWith(null);
});

test("the card gives the reason and the next step, each test, and what the verdict lists", () => {
  const { host } = card(
    message({
      state: "failed",
      why: "The sketch is newer.",
      next: "Run `orbe test`.",
      tests: [
        { file: "tests/a.test", outcome: "failed", why: "Line 5: `expect @led1 lit`. At 50ms: led1 off" },
        { file: "tests/hold.test", about: "Holds the button.", outcome: "problem" },
        { file: "tests/ok.test", outcome: "passed" },
        { file: "tests/late.test", outcome: "not_run" },
      ],
      lists: [{ title: "Problems", lines: ["led1 takes 40 mA"] }],
    }),
  );
  expect([...host.querySelectorAll("p, li, h3")].map((each) => each.textContent)).toEqual([
    "The sketch is newer.",
    "Run orbe test.",
    "Failed: a.testLine 5: expect @led1 lit. At 50ms: led1 off",
    "Failed: hold.testHolds the button.",
    "Passed: ok.test",
    "late.testNot run this time",
    "Problems",
    "led1 takes 40 mA",
  ]);
  expect([...host.querySelectorAll("code")].map((code) => code.textContent)).toEqual(["orbe test", "expect @led1 lit"]);
});
