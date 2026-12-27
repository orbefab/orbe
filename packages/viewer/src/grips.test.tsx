// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, test, vi } from "vitest";
import { FoldGrips, type Grip, traySplit } from "./grips";
import type { Ref } from "./protocol";
import { Room } from "./room";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}
globalThis.IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  document.body.replaceChildren();
});

const button = (name: string): Grip => ({ kind: "button", ref: `@${name}` as Ref, name });

test("the tray shows what fits, in order, and always the one touched last", () => {
  const all = ["a", "b", "c", "d", "e"].map(button);
  expect(traySplit(all, null, 1000)).toEqual({ shown: all, rest: 0 });
  const names = (at: Ref | null) => traySplit(all, at, 300).shown.map(({ name }) => name);
  expect(names(null)).toEqual(["a", "b"]);
  expect(names("@e")).toEqual(["a", "e"]);
  expect(traySplit(all, "@e", 300).rest).toBe(3);
});

test("the folded button has a dot while something is not as the scene has it", () => {
  const room = new Room();
  const set = vi.fn();
  const host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  act(() => root?.render(<FoldGrips folded room={room} set={set} />));
  const dot = () => host.querySelector("[data-testid=fold-dot]");
  expect(dot()).toBeNull();
  act(() => room.hold({ side: 30, front: 0, turn: 0 }));
  expect(dot()).not.toBeNull();
  act(() => room.keep(false));
  expect(dot()).toBeNull();
  act(() => host.querySelector("button")?.click());
  expect(set).toHaveBeenCalledWith(false);
});
