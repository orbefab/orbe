import { Quaternion, Vector3 } from "three";
import { describe, expect, test } from "vitest";
import type { Command, FrameMessage, LiveParam, Ref, SceneMessage } from "./protocol";
import { FLAT, Gyro, type Lean, leanTo, leanTurn, MOST, Tilt } from "./tilt";

const AXES = ["x", "y", "z"] as const;
const params: LiveParam[] = [
  ...AXES.map((axis): LiveParam => ({ ref: `@imu1.accel_${axis}` as Ref, unit: "g", min: -2, max: 2, start: axis === "z" ? 1 : 0 })),
  ...AXES.map((axis): LiveParam => ({ ref: `@imu1.gyro_${axis}` as Ref, unit: "deg/s", min: -250, max: 250, start: 0 })),
];
/** A quarter turn about up, as a chip plugged in sideways: its x points to the back. */
const SIDEWAYS = [0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const STRAIGHT = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const sceneOf = (matrix: readonly number[], live: readonly LiveParam[] = params) => ({ params: live, built: { instances: [{ path: "imu1", matrix }] } }) as unknown as SceneMessage;

/** A session that takes every `set` and moves on 40 ms for each round. */
function session(matrix: readonly number[], state: FrameMessage["state"] = "playing") {
  const tilt = Tilt.of(sceneOf(matrix)) as Tilt;
  const values = params.map(({ start }) => start);
  const rests: Command[] = [];
  let t_ps = 0;
  const send = async (command: Command) => {
    if (command.cmd !== "set" || !("ref" in command)) throw new Error("not a set of a param");
    if ("rest" in command) rests.push(command);
    values[params.findIndex(({ ref }) => ref === command.ref)] = Number(command.value);
  };
  /** Turns, and says how often it asked. */
  const go = async (to: Lean) => {
    for (let round = 1; round < 200; round += 1) {
      const more = await tilt.step(to, { state, t_ps, params: [...values] } as unknown as FrameMessage, send);
      if (state === "playing") t_ps += 40e9;
      if (!more) return round;
    }
    throw new Error("it never came to rest");
  };
  return { tilt, values, rests, go, lean: () => tilt.lean(values) };
}

const near = (values: readonly number[], wanted: readonly number[]) => {
  for (const [k, value] of values.entries()) expect(value).toBeCloseTo(wanted[k] as number, 2);
};

describe("the lean", () => {
  test("is there for a chip that feels gravity three ways, and for no other", () => {
    expect(Tilt.of(sceneOf(STRAIGHT, params.slice(0, 2)))).toBeNull();
    expect(Tilt.of(sceneOf(STRAIGHT, params.slice(3)))).toBeNull();
    const tilt = Tilt.of(sceneOf(STRAIGHT));
    expect(params.every((param) => tilt?.has(param))).toBe(true);
  });

  test("goes no farther than on edge, both ways together", () => {
    expect(leanTo(30, -40)).toEqual({ side: 30, front: -40 });
    const { side, front } = leanTo(90, 90);
    expect([side, Math.hypot(side, front)]).toEqual([front, expect.closeTo(MOST)]);
  });

  test("puts the right side down for the side, and the near side for the front", () => {
    expect(new Vector3(1, 0, 0).applyQuaternion(leanTurn({ side: 30, front: 0 })).z).toBeCloseTo(-0.5);
    expect(new Vector3(0, -1, 0).applyQuaternion(leanTurn({ side: 0, front: 30 })).z).toBeCloseTo(-0.5);
  });
});

describe("a chip on a build that leans", () => {
  test("feels gravity on its own axes, however it is plugged in", async () => {
    const straight = session(STRAIGHT);
    await straight.go({ side: 30, front: 0 });
    near(straight.values, [-0.5, 0, 0.866, 0, 0, 0]);
    const sideways = session(SIDEWAYS);
    await sideways.go({ side: 30, front: 0 });
    near(sideways.values, [0, 0.5, 0.866, 0, 0, 0]);
    for (const { lean } of [straight, sideways]) expect(lean()).toEqual({ side: expect.closeTo(30, 0), front: expect.closeTo(0, 0) });
  });

  test("turns on the way there, rests once there, and lets go of a turn when the page goes away", async () => {
    const { values, rests, go } = session(STRAIGHT);
    expect(await go({ side: 0, front: 60 })).toBeGreaterThan(3);
    expect(values.slice(3)).toEqual([0, 0, 0]);
    expect(rests.length).toBeGreaterThan(2);
    expect(rests.every((command) => "rest" in command && command.rest === 0)).toBe(true);
  });

  test("reads just what the scene starts it at once it is level again", async () => {
    const { values, go, lean } = session(SIDEWAYS);
    await go({ side: -50, front: 20 });
    await go(FLAT);
    expect(values).toEqual(params.map(({ start }) => start));
    expect(lean()).toEqual(FLAT);
  });

  test("goes there at once in a paused session, with no turn rate", async () => {
    const { rests, go, lean } = session(STRAIGHT, "paused");
    expect(await go({ side: 0, front: 45 })).toBe(1);
    expect(rests).toEqual([]);
    expect(lean().front).toBeCloseTo(45, 0);
  });
});

test("the rates of a gyroscope add up to the turn, whatever the time between them", () => {
  const gyro = new Gyro(new Quaternion(), 0);
  let t = 0;
  let sum = 0;
  let rate = 0;
  for (let k = 1; k <= 60; k += 1) {
    const gone = [20, 45, 70, 33][k % 4] as number;
    t += gone;
    sum += rate * (gone / 1000);
    rate = gyro.next(leanTurn({ side: 0, front: Math.min(60, k * 2) }), t)[0] as number;
  }
  expect(Math.abs(sum - 60)).toBeLessThan(1);
  expect(rate).toBe(0);
});
