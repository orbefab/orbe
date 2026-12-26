// @vitest-environment happy-dom
import { beforeEach, expect, test, vi } from "vitest";
import { BACKGROUNDS } from "./backgrounds";

const kept = new Map<string, string>();

beforeEach(() => {
  vi.resetModules();
  kept.clear();
  vi.stubGlobal("localStorage", { getItem: (key: string) => kept.get(key) ?? null, setItem: (key: string, value: string) => kept.set(key, value) });
});

test("each background has its own name and a room the shaders have places for", () => {
  expect(new Set(BACKGROUNDS.map((each) => each.id)).size).toBe(BACKGROUNDS.length);
  for (const { room } of BACKGROUNDS) expect(room.lamps.length).toBeLessThanOrEqual(3);
  expect(new Set(BACKGROUNDS.map((each) => each.theme))).toEqual(new Set(["dark", "light"]));
});

test("the page keeps the background a person picks, and passes over one it does not know", async () => {
  const before = await import("./backgrounds");
  before.setBackground("blueprint");
  before.setBackground("moon");
  expect(before.background().id).toBe("blueprint");
  vi.resetModules();
  const after = await import("./backgrounds");
  expect(after.background().id).toBe("blueprint");
  kept.set("orbe-viewer-background", "moon");
  vi.resetModules();
  expect(BACKGROUNDS.map((each) => each.id)).toContain((await import("./backgrounds")).background().id);
});
