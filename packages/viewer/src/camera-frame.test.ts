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

const DOWN = { polar: 1e-4, azimuth: 0, fov: 8 };

test("a scene under 16 mm across is framed as 16 mm", () => {
  const far = (...at: Parameters<typeof box>) => frameView([box(...at)], VIEW, DOWN).distance;
  expect(far(0, 0, 0, 1, 1, 1)).toBeLessThan(far(-30, 0, -30, 30, 1, 30));
  expect(frameView([box(0, 0, 0, 1, 1, 1)], VIEW).target).toEqual([0.5, 0.5, 0.5]);
});

test("a board as wide as a phone allows fills nine tenths of it, and no width jumps", () => {
  // 100 mm wide and flat, so only the width decides.
  const span = (width: number) => {
    const height = 720;
    const { distance } = frameView([box(0, 0, 0, 100, 0, 20)], { width, height }, DOWN);
    return (100 / (2 * distance * Math.tan((DOWN.fov * Math.PI) / 360))) * height;
  };
  expect(span(390)).toBeCloseTo(351, 1);
  expect(span(1280)).toBeCloseTo(1280 - 112, 1);
  for (let width = 320; width < 1280; width += 1) {
    const wider = span(width + 1) - span(width);
    expect(wider).toBeGreaterThanOrEqual(0);
    expect(wider).toBeLessThanOrEqual(1.01);
  }
});
