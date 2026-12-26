import { Box3, Matrix4, Quaternion, Vector3 } from "three";
import { describe, expect, it } from "vitest";
import { caught, FLAT, feltGravity, Gyro, heard, leanTurn, MOST } from "./room";

/** A part lying flat: its own +Z is the bench's up, and its own +Y the back of the bench. */
const PART = new Matrix4().makeBasis(new Vector3(1, 0, 0), new Vector3(0, 0, -1), new Vector3(0, 1, 0));
const held = (side: number, front: number, turn = 0) =>
  new Matrix4().makeRotationFromQuaternion(leanTurn({ side, front, turn })).multiply(PART);
const round = (value: readonly number[]) => value.map((v) => Math.round(v * 100) / 100 + 0);

describe("the lean", () => {
  it("reads 1 g up when flat, and on another axis on its side", () => {
    expect(round(feltGravity(held(0, 0)))).toEqual([0, 0, 1]);
    expect(round(feltGravity(held(90, 0)))).toEqual([-1, 0, 0]);
    expect(round(feltGravity(held(0, 90)))).toEqual([0, 1, 0]);
    expect(round(feltGravity(held(30, 0)))).toEqual([-0.5, 0, 0.87]);
  });
  it("feels the bench's down whichever way the build was turned first", () => {
    expect(round(feltGravity(held(0, 0, 70)))).toEqual([0, 0, 1]);
    expect(round(feltGravity(held(90, 0, 90)))).toEqual([0, 1, 0]);
  });
  it("settles flat, straight and on edge, and goes no further", () => {
    expect(caught(1, -2, 5)).toEqual({ ...FLAT, turn: 5 });
    expect(caught(40, 1, 0)).toEqual({ side: 40, front: 0, turn: 0 });
    expect(caught(0, -200, 0)).toEqual({ side: 0, front: -MOST, turn: 0 });
  });
});

describe("the gyroscope", () => {
  it("sends rates that add up to the turn the build made, however uneven the pictures", () => {
    const gyro = new Gyro();
    const at = new Quaternion();
    let rate: readonly number[] = gyro.next(at, 0);
    const summed = new Quaternion();
    let t = 0;
    for (let k = 1; k <= 60; k += 1) {
      const ms = [16, 40, 90, 25][k % 4] as number;
      t += ms;
      const speed = new Vector3(...(rate as [number, number, number])).multiplyScalar(Math.PI / 180);
      if (speed.length() > 0) {
        summed.multiply(new Quaternion().setFromAxisAngle(speed.clone().normalize(), (speed.length() * ms) / 1000));
      }
      rate = gyro.next(leanTurn({ side: Math.min(60, k * 2), front: Math.min(20, k), turn: 0 }), t);
    }
    expect((summed.angleTo(leanTurn({ side: 60, front: 20, turn: 0 })) * 180) / Math.PI).toBeLessThan(0.2);
    expect(rate).toEqual([0, 0, 0]);
  });
  it("reads no turn while the circuit is paused", () => {
    const gyro = new Gyro();
    gyro.next(new Quaternion(), 100);
    expect(gyro.next(leanTurn({ side: 50, front: 0, turn: 0 }), 100)).toEqual([0, 0, 0]);
  });
});

describe("the distance", () => {
  const [from, along] = [new Vector3(0, 10, 0), new Vector3(0, 0, -1)];
  const block = (x: number, z: number) => new Box3(new Vector3(x - 24, 0, z - 9), new Vector3(x + 24, 48, z + 9));
  it("is to the near face of the block, and nothing when the block is out of the cone", () => {
    expect(heard(from, along, block(0, -109))).toBeCloseTo(100);
    expect(heard(from, along, block(90, -109))).toBeNull();
    expect(heard(from, along, block(0, 60))).toBeNull();
  });
});
