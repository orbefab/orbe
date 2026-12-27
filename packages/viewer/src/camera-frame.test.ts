import { expect, test } from "vitest";
import { frameView, union } from "./camera-frame";
import type { Box } from "./camera-frame";

const VIEW = { width: 800, height: 600 };

function box(minX: number, minY: number, minZ: number, maxX: number, maxY: number, maxZ: number): Box {
  return { min: [minX, minY, minZ], max: [maxX, maxY, maxZ] };
}

test("an empty scene unions to a point at the origin", () => {
  expect(union([])).toEqual({ min: [0, 0, 0], max: [0, 0, 0] });
});

/** How many px of a picture 1 mm at the build is, seen from straight above through a narrow lens. */
const FROM_ABOVE = { polar: 0, azimuth: 0, fov: 1 };
const perMm = (boxes: readonly Box[], view = VIEW) => view.height / (2 * frameView(boxes, view, FROM_ABOVE).distance * Math.tan((FROM_ABOVE.fov * Math.PI) / 360));

test("a small scene is drawn no larger than one that fills the picture from the least distance", () => {
  const tiny = perMm([box(0, 0, 0, 1, 0, 1)]);
  expect(tiny).toBeCloseTo(perMm([box(0, 0, 0, 2, 0, 2)]), 5);
  expect(perMm([box(-30, 0, -30, 30, 0, 30)])).toBeLessThan(tiny);
});

test("a board as wide as a phone allows fills nine tenths of it, and no width jumps", () => {
  // 100 mm wide and thin, so only the width decides.
  const span = (width: number) => perMm([box(0, 0, 0, 100, 0, 20)], { width, height: 720 }) * 100;
  expect(span(390)).toBeCloseTo(351, 5);
  expect(span(1280)).toBeCloseTo(1280 - 112, 5);
  for (let width = 320; width < 1280; width += 1) {
    const wider = span(width + 1) - span(width);
    expect(wider).toBeGreaterThanOrEqual(0);
    expect(wider).toBeLessThanOrEqual(1.001);
  }
});
