// @vitest-environment happy-dom
import { beforeEach, expect, test, vi } from "vitest";
import { BACKGROUNDS } from "./backgrounds";
import { matUnder } from "./stage";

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
  expect(background().id).toBe(BACKGROUNDS[0].id);
});

test("the field is a whole number of cm, its zero lies on lines through the build's edges, and no build stands on the mark", () => {
  for (const each of BACKGROUNDS)
    for (const [wide, deep] of [[12, 12], [54, 54], [131.4, 72.2], [520, 90]] as const) {
      const [left, front] = [-7, deep + 3];
      const { sheet, field } = matUnder({ min: [left, 0, 3], max: [left + wide, 20, front] }, each.rim);
      const [x, z] = [field[0] - field[2], field[1] + field[3]];
      expect((field[2] * 2) % 10).toBeCloseTo(0);
      expect((field[3] * 2) % 10).toBeCloseTo(0);
      expect([left - x, z - front]).toEqual([expect.closeTo(20), expect.closeTo(20)]);
      const mark = each.print?.mark;
      if (mark === undefined) continue;
      const reach = mark.high / 2;
      const [mx, mz] = mark.in === "zero" ? [x, z] : [field[0] + field[2] - reach, sheet[1] - sheet[3] + mark.in];
      expect(Math.abs(mx - sheet[0]) + reach).toBeLessThanOrEqual(sheet[2]);
      expect(Math.abs(mz - sheet[1]) + reach).toBeLessThanOrEqual(sheet[3]);
      expect(mx + reach < left || mx - reach > left + wide || mz + reach < 3 || mz - reach > front, `${each.id} ${wide}`).toBe(true);
    }
});

test("a page keeps the background a person picks, and passes over one it no longer has", async () => {
  (await opened()).pickBackground("blueprint");
  document.documentElement.className = "light";
  expect((await opened()).background().id).toBe("blueprint");
  kept.set("orbe-viewer-background", "moon");
  expect((await opened()).background().theme).toBe("light");
});
