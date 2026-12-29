// @vitest-environment happy-dom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, test } from "vitest";
import { ScreenMarks, wrongScreens } from "./screen-mark";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}

// React runs act() only when the test environment says so.
globalThis.IS_REACT_ACT_ENVIRONMENT = true;

test("each screen a frame says is wrong has a mark, and none once the frame leaves it out", () => {
  const root = createRoot(document.body.appendChild(document.createElement("div")));
  const nodes = { current: new Map<string, HTMLElement>() };
  const shows = (wrong: readonly boolean[] | undefined) => {
    act(() => root.render(<ScreenMarks nodes={nodes} wrong={wrongScreens(wrong)} />));
    return [...document.querySelectorAll("[data-testid=screen-wrong]")].map((mark) => [mark.getAttribute("data-channel"), mark.textContent]);
  };
  expect(shows([false, true])).toEqual([["1", "!Likely wrong on the real screen"]]);
  expect([...nodes.current.keys()]).toEqual(["1"]);
  expect(shows(undefined)).toEqual([]);
  expect(nodes.current.size).toBe(0);
  act(() => root.unmount());
});
