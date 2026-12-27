import { Matrix4, Quaternion, Vector3 } from "three";
import { describe, expect, it } from "vitest";
import { type Arc, caught, drawnAt, FLAT, feltGravity, Gyro, leanTurn, luxAt, MOST, shareOf } from "./room";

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

describe("a sensor's line", () => {
  it("is as long as it says close by, and then each doubling is the same step", () => {
    expect(drawnAt(20)).toBe(20);
    expect(drawnAt(40)).toBe(40);
    const step = drawnAt(80) - drawnAt(40);
    expect(drawnAt(160) - drawnAt(80)).toBeCloseTo(step);
    expect(drawnAt(4000)).toBeLessThan(230);
  });
});

describe("the light", () => {
  const arc: Arc = { channel: 0, middle: new Vector3(), wide: 80, high: 60, from: 0, to: 100000 };
  it("is dark at the left end and full sun at the right, and every place is one reading", () => {
    expect(luxAt(arc, 0)).toBe(0);
    expect(luxAt(arc, 1)).toBe(100000);
    expect(luxAt(arc, 0.6)).toBe(1000);
    for (const lux of [10, 60, 500, 20000]) expect(luxAt(arc, shareOf(arc, lux))).toBe(lux);
  });
});
