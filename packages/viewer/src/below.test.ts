import { Vector3 } from "three";
import { expect, test } from "vitest";
import { EDGE, heightOver, LOWEST, lowestFrom, roomTurn } from "./below";

const board = { min: [-40, 0, -25], max: [40, 12, 25] } as const;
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
