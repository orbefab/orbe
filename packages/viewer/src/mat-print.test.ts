import { expect, test } from "vitest";
import { BACKGROUNDS } from "./backgrounds";
import type { Box } from "./camera-frame";
import { MARK_WIDE, spread } from "./mat-print";
import { matUnder } from "./stage-look";

const printed = BACKGROUNDS.filter((each) => each.mat?.print !== undefined);
const box = (wide: number, deep: number): Box => ({ min: [-7, 0, 3], max: [wide - 7, 20, deep + 3] });

test("no build stands on the mark, from a small knob to a build half a metre wide", () => {
  expect(printed.length).toBeGreaterThan(0);
  for (const each of printed) {
    const print = each.mat?.print;
    if (print?.mark === undefined) continue;
    for (const [wide, deep] of [[12, 12], [54, 54], [131.4, 72.2], [520, 90]] as const) {
      const build = box(wide, deep);
      const { sheet, field } = matUnder(each.mat, build);
      const { as, high, in: deep_ } = print.mark;
      // The mark's box: around the field's zero, or in the back rim with its right end on the field's.
      const [left, right, back, front] =
        deep_ === "zero"
          ? [field.x - field.z - high / 2, field.x - field.z + high / 2, field.y + field.w - high / 2, field.y + field.w + high / 2]
          : [field.x + field.z - high * MARK_WIDE[as], field.x + field.z, sheet.y - sheet.w + deep_ - high / 2, sheet.y - sheet.w + deep_ + high / 2];
      expect(left).toBeGreaterThanOrEqual(sheet.x - sheet.z);
      expect(right).toBeLessThanOrEqual(sheet.x + sheet.z);
      expect(back).toBeGreaterThanOrEqual(sheet.y - sheet.w);
      expect(front).toBeLessThanOrEqual(sheet.y + sheet.w);
      expect(front < build.min[2] || back > build.max[2] || right < build.min[0] || left > build.max[0], `${each.id} ${wide}`).toBe(true);
    }
  }
});

test("a printed field is a whole number of cm, and its lines start where the build does", () => {
  const build = box(131.4, 72.2);
  for (const each of printed) {
    const { field } = matUnder(each.mat, build);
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
