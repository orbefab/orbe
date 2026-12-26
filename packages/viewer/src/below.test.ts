import { Spherical, Vector3 } from "three";
import { expect, test } from "vitest";
import { across, EDGE, edgeAt, heightOver, pushFor, roomTurn, swingAt } from "./below";

const board = { min: [-40, 0, -25], max: [40, 12, 25] } as const;
const at = (place: Spherical) => new Vector3().setFromSpherical(place);

test("the other side is as low as this one is high, round the back, and there and back is home", () => {
  const from = new Spherical(200, 0.8, -0.6);
  const eye = at(from);
  const under = at(across(from));
  expect(under.x).toBeCloseTo(eye.x);
  expect(under.y).toBeCloseTo(-eye.y);
  expect(under.z).toBeCloseTo(-eye.z);
  expect(at(across(across(from))).distanceTo(eye)).toBeCloseTo(0);
});

test("a swing starts and ends where it should, takes the nearer side and never nears a pole", () => {
  const from = new Spherical(200, 0.82, (-35 * Math.PI) / 180);
  const to = across(from);
  expect(at(swingAt(from, to, 0)).distanceTo(at(from))).toBeCloseTo(0);
  expect(at(swingAt(from, to, 1)).distanceTo(at(to))).toBeCloseTo(0);
  const middle = swingAt(from, to, 0.5);
  expect(middle.phi).toBeCloseTo(Math.PI / 2);
  expect(Math.abs(middle.theta - from.theta)).toBeLessThan(Math.PI / 2);
});

test("a finger from above and any drag on a page that scrolls stay above the table", () => {
  expect(pushFor(true, false, false)).toBe(Number.POSITIVE_INFINITY);
  expect(pushFor(true, true, true)).toBe(Number.POSITIVE_INFINITY);
  expect(pushFor(false, true, true)).toBe(Number.POSITIVE_INFINITY);
  expect(pushFor(true, true, false)).toBeLessThan(pushFor(false, false, false));
});

test("the edge gives a little under a drag that may pass, and not at all under one that may not", () => {
  expect(edgeAt(200, Number.POSITIVE_INFINITY)).toBe(EDGE);
  expect(edgeAt(0, 40)).toBe(EDGE);
  expect(edgeAt(40, 40)).toBeGreaterThan(EDGE);
  expect(edgeAt(40, 40)).toBeLessThan(Math.PI / 2);
});

test("the room stays put above the table and has turned right over below it", () => {
  const standing = heightOver(board, new Vector3(0, 200 * Math.cos(EDGE), 200 * Math.sin(EDGE)));
  expect(roomTurn(standing)).toBe(0);
  expect(heightOver(board, new Vector3(0, -120, 100))).toBeLessThan(0);
  expect(roomTurn(heightOver(board, new Vector3(0, -120, 100)))).toBeCloseTo(Math.PI);
});
