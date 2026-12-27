import { Vector3 } from "three";
import { expect, test } from "vitest";
import { floorOf, heightOver, roomTurn } from "./below";

const board = { min: [-40, 0, -25], max: [40, 12, 25] } as const;

test("the room stays put for a camera over the floor and has turned right over for one below it", () => {
  const from = (y: number) => heightOver(board, new Vector3(0, y, 200));
  expect(from(floorOf(board))).toBe(0);
  expect(roomTurn(from(40))).toBe(0);
  expect(from(-120)).toBeLessThan(0);
  expect(roomTurn(from(-120))).toBeCloseTo(Math.PI);
});
