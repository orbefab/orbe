import { Vector3 } from "three";
import { expect, test } from "vitest";
import { CAMERA_FOV_DEG } from "../camera-frame";
import { closer, eyeOf, fovAt, nearest, type Side, sideAt, SIDES, standFor, stretch, swingAt } from "./sides";

const BOARD = [{ min: [-40, 0, -25], max: [40, 12, 25] }] as const;
const VIEW = { width: 800, height: 600 };
/** Half the picture's height on the build, in mm: what a person sees of it. */
const shows = ({ polar, distance }: { polar: number; distance: number }) => distance * Math.tan((fovAt(polar) * Math.PI) / 360);

test("each side is seen from where its name says", () => {
  const eye = (side: Side) => eyeOf(standFor(side, BOARD, VIEW)).sub(standFor(side, BOARD, VIEW).target).normalize();
  expect(eye("top").y).toBeCloseTo(1);
  expect(eye("below").y).toBeCloseTo(-1);
  expect(eye("front").z).toBeGreaterThan(0.9);
  expect(eye("back").z).toBeLessThan(-0.9);
  expect(eye("left").x).toBeLessThan(-0.9);
  expect(eye("right").x).toBeGreaterThan(0.9);
});

test("a view is on a side only when it also stands upright there", () => {
  expect(sideAt(SIDES.top.polar, 0)).toBe("top");
  expect(sideAt(SIDES.top.polar, 1)).toBeNull();
  expect(sideAt(SIDES.back.polar, -Math.PI)).toBe("back");
  expect(sideAt(0.8, -0.6)).toBeNull();
});

test("a swing starts and ends where it should, by the nearer way, and the picture never jumps in size", () => {
  const from = standFor("home", BOARD, VIEW);
  const to = standFor("top", BOARD, VIEW);
  expect(eyeOf(swingAt(from, to, 0)).distanceTo(eyeOf(from))).toBeCloseTo(0);
  expect(eyeOf(swingAt(from, to, 1)).distanceTo(eyeOf(to))).toBeCloseTo(0);
  expect(Math.abs(nearest(swingAt(standFor("back", BOARD, VIEW), standFor("left", BOARD, VIEW), 0.5).azimuth))).toBeCloseTo((3 * Math.PI) / 4);
  const [low, high] = [Math.min(shows(from), shows(to)), Math.max(shows(from), shows(to))];
  for (let share = 0; share <= 1; share += 0.05) {
    expect(shows(swingAt(from, to, share))).toBeGreaterThan(low - 1e-6);
    expect(shows(swingAt(from, to, share))).toBeLessThan(high + 1e-6);
  }
});

test("the lens is long straight over and under the build, and the usual one from the side", () => {
  expect(fovAt(0)).toBeCloseTo(8);
  expect(fovAt(Math.PI)).toBeCloseTo(8);
  expect(fovAt(Math.PI / 2)).toBe(CAMERA_FOV_DEG);
  expect(stretch(Math.PI / 2)).toBeCloseTo(1);
});

test("two taps go closer to a spot, and two more show the whole build from the same way", () => {
  const now = standFor("home", BOARD, VIEW);
  const near = closer(now, new Vector3(20, 5, 5), BOARD, VIEW);
  expect(near.distance).toBeLessThan(now.distance / 2);
  expect(near.target.x).toBe(20);
  const out = closer(near, new Vector3(0, 0, 0), BOARD, VIEW);
  expect(out.distance).toBeCloseTo(now.distance);
  expect(out.target.distanceTo(now.target)).toBeCloseTo(0);
});
