import { expect, test } from "vitest";
import { BACKGROUNDS } from "./backgrounds";
import type { Box } from "./camera-frame";
import { RING_MM, spread } from "./mat-print";
import { around } from "./stage-look";

const box = (wide: number, deep: number): Box => ({ min: [-7, 0, 3], max: [wide - 7, 20, deep + 3] });
const both = BACKGROUNDS.flatMap((each) => [each, each.light]);

test("every background has the ring, and no build stands on it, from a small knob to half a metre", () => {
  for (const each of both) {
    const print = each?.print;
    expect(print, each?.id).toBeDefined();
    for (const [wide, deep] of [[12, 12], [54, 54], [131.4, 72.2], [520, 90]] as const) {
      const build = box(wide, deep);
      const { sheet, ring } = around(print, build);
      // Behind the build, with room between them, and near its right end.
      expect(build.min[2] - (ring.y + RING_MM / 2)).toBeGreaterThanOrEqual(15);
      expect(Math.abs(ring.x - build.max[0])).toBeLessThanOrEqual(30);
      if (each?.mat === undefined) continue;
      expect(ring.x + RING_MM / 2).toBeLessThanOrEqual(sheet.x + sheet.z);
      expect(ring.y - RING_MM / 2).toBeGreaterThanOrEqual(sheet.y - sheet.w);
    }
  }
});

test("the field is a whole number of cm, and its lines start where the build does", () => {
  const build = box(131.4, 72.2);
  for (const each of both) {
    const { field } = around(each?.print, build);
    expect((field.z * 2) % 10).toBeCloseTo(0);
    expect((field.w * 2) % 10).toBeCloseTo(0);
    expect((build.min[0] - (field.x - field.z)) % 10).toBeCloseTo(0);
    expect((field.y + field.w - build.max[2]) % 10).toBeCloseTo(0);
  }
});

test("the distance to a point grows by the straight line", () => {
  const grid = new Float64Array(35).fill(1e12);
  grid[2 * 7 + 3] = 0;
  spread(grid, 7, 5);
  expect(grid[0]).toBe(3 ** 2 + 2 ** 2);
  expect(grid[4 * 7 + 6]).toBe(3 ** 2 + 2 ** 2);
  expect(grid[2 * 7 + 3]).toBe(0);
});
