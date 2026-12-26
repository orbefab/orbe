// @vitest-environment happy-dom
import { beforeEach, expect, test, vi } from "vitest";
import { BACKGROUNDS } from "./backgrounds";

const kept = new Map<string, string>();
let lightDevice = false;

beforeEach(() => {
  kept.clear();
  lightDevice = false;
  document.documentElement.className = "";
  vi.stubGlobal("localStorage", { getItem: (key: string) => kept.get(key) ?? null, setItem: (key: string, value: string) => kept.set(key, value) });
  vi.stubGlobal("matchMedia", () => ({ matches: lightDevice }));
});

/** A page that has just opened. */
async function opened() {
  vi.resetModules();
  return import("./backgrounds");
}

test("each background has a name of its own", () => {
  expect(new Set(BACKGROUNDS.map((each) => each.id)).size).toBe(BACKGROUNDS.length);
  expect(new Set(BACKGROUNDS.map((each) => each.name)).size).toBe(BACKGROUNDS.length);
});

test("a page starts as the device is, and the page's own light or dark goes first", async () => {
  const { background } = await opened();
  expect(background().theme).toBe("dark");
  lightDevice = true;
  expect(background().theme).toBe("light");
  document.documentElement.className = "dark";
  expect(background().theme).toBe("dark");
  lightDevice = false;
  document.documentElement.className = "light";
  expect(background().theme).toBe("light");
});

test("a page keeps the background a person picks, and passes over one it no longer has", async () => {
  (await opened()).pickBackground("blueprint");
  document.documentElement.className = "light";
  expect((await opened()).background().id).toBe("blueprint");
  kept.set("orbe-viewer-background", "moon");
  expect((await opened()).background().theme).toBe("light");
});
