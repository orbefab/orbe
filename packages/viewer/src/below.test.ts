import { Spherical, Vector3 } from "three";
import { expect, test } from "vitest";
import { across, EDGE, heightOver, LOWEST, lowestFrom, roomTurn, swingAt } from "./below";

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

test("an open table stops no drag at any height, and a closed one eases the camera up to its edge", () => {
  for (const polar of [0.5, EDGE, Math.PI / 2, 2.5]) expect(lowestFrom(polar, true)).toBe(LOWEST);
  expect(lowestFrom(0.5, false)).toBe(EDGE);
  let polar = Math.PI / 2;
  for (let frame = 0; frame < 30; frame++) {
    const next = lowestFrom(polar, false);
    expect(next).toBeLessThan(polar);
    expect(polar - next).toBeLessThan(0.04);
    polar = next;
  }
  expect(polar).toBeCloseTo(EDGE, 2);
});

test("the room stays put above the table and has turned right over below it", () => {
  const standing = heightOver(board, new Vector3(0, 200 * Math.cos(EDGE), 200 * Math.sin(EDGE)));
  expect(roomTurn(standing)).toBe(0);
  expect(heightOver(board, new Vector3(0, -120, 100))).toBeLessThan(0);
  expect(roomTurn(heightOver(board, new Vector3(0, -120, 100)))).toBeCloseTo(Math.PI);
});
