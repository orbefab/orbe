import { Matrix4, Vector3 } from "three";
import { describe, expect, it } from "vitest";
import type { SceneMessage } from "./protocol";
import type { Senses } from "./senses";
import { problemText, readThings, solidsAt } from "./things";

const SENSES: Senses = {
  eye: { senses: [{ what: "distance", sets: "distance", eye: [0, -10, 20], looks: [0, -1, 0], reach: [0.02, 4] }] },
  pir: { senses: [{ what: "motion", sets: "motion", eye: [0, 0, 20], looks: [0, 0, 1], reads: "movement" }] },
  cell: { senses: [{ what: "light", world: "light", eye: [0, 0, 20], looks: [0, 0, 1] }] },
  imu: { senses: [{ what: "tilt", by: "leaning", eye: [0, 0, 5], looks: [0, 0, 1] }] },
};
const PARTS = [["us", "eye", 0], ["pir", "pir", 100], ["ldr", "cell", 200], ["tilt", "imu", 300], ["led", "led", 400]] as const;
/** Parts 20 mm wide and 20 mm tall in a row, 100 mm apart. */
const scene = (world = true) =>
  ({
    instances: PARTS.map(([name, part]) => ({ name, part, params: {}, children: [], placement: null })),
    parts: Object.fromEntries(PARTS.map(([, part]) => [part, { model: "x" }])),
    built: { boxes: PARTS.map(([, , x]) => ({ min: [x - 10, 0, -10], max: [x + 10, 20, 10] })), instances: PARTS.map(([path, part, x]) => ({ path, part, matrix: new Matrix4().makeTranslation(x, 0, 0).elements, pressable: false })), slides: [], turns: [], wires: [] },
    channels: { switches: ["@btn"], pins: [], leds: [], horns: [], pixels: [] },
    params: [
      { ref: "@us.distance", start: 1, min: 0, max: 10, step: 0.01, unit: "m" },
      { ref: "@pir.motion", start: 0, bool: true, unit: "" },
    ],
    ...(world ? { world: [{ name: "light", min: 0, max: 100000, scale: { kind: "log" }, start: 300, unit: "lx" }] } : {}),
  }) as unknown as SceneMessage;
const read = (things: unknown, world = true) => {
  const found = readThings(typeof things === "string" ? things : JSON.stringify({ format: 1, things }), scene(world), SENSES);
  return { ...found, says: found.problems.map(problemText) };
};
const middle = (matrix: Matrix4) => new Vector3().setFromMatrixPosition(matrix);

describe("a ready-made thing", () => {
  it("goes straight away from the sensor, and reads what the file says at both ends", () => {
    const { things, says } = read({ hand: { ready: "hand", at: "@us", from: 0.03, to: 1 } });
    expect(says).toEqual([]);
    const [hand] = things;
    expect([hand?.value(0), hand?.value(1)]).toEqual([0.03, 1]);
    const [near, far] = [middle(hand?.pose(0) as Matrix4), middle(hand?.pose(1) as Matrix4)];
    expect(near.y).toBeCloseTo(-40, 0);
    expect(far.y).toBeLessThan(-120);
    expect(far.x).toBeCloseTo(near.x);
    expect(hand?.share(hand.value(0.5))).toBeCloseTo(0.5, 1);
  });
  it("is on while it moves at a motion sensor", () => {
    const { things, says } = read({ hand: { ready: "hand", at: "@pir" } });
    expect(says).toEqual([]);
    expect(things[0]?.whileMoving).toBe(true);
  });
  it("covers what the sensor reads when the file gives no ends", () => {
    const [sun] = read({ sun: { ready: "sun", at: "@ldr" } }).things;
    expect([sun?.value(0), sun?.value(1)]).toEqual([0, 100000]);
  });
});

const DOOR = { at: "@us", moving: [{ box: [4, 30, 30], at: [0, 0, 15] }], moves: { line: [[20, 0, 0], [110, 0, 0]] }, sets: { input: "@us.distance", from: 0.03, to: 1 } };
describe("a thing of simple shapes", () => {
  it("has its zero on the bench under the sensor's face, with x ahead of it", () => {
    const { things, says } = read({ door: DOOR });
    expect(says).toEqual([]);
    expect(middle(things[0]?.pose(0) as Matrix4).toArray().map(Math.round)).toEqual([0, -30, 0]);
  });
  it("turns about its own point", () => {
    const { things } = read({ lid: { ...DOOR, moves: { turn: [0, 90], about: [20, 0, 0], axis: "z" } } });
    expect(new Vector3(30, 0, 5).applyMatrix4(things[0]?.pose(1) as Matrix4).toArray().map(Math.round)).toEqual([10, -30, 5]);
  });
  it("is at one of two places, and presses a button there", () => {
    const { things } = read({ door: { ...DOOR, moves: { places: [[20, 0, 0], [110, 0, 0]] }, sets: { input: "@btn", from: false, to: true } } });
    expect([0, 0.4, 0.6, 1].map((share) => things[0]?.value(share))).toEqual([0, 0, 1, 1]);
    expect(things[0]?.input.command(1)).toEqual({ cmd: "press", ref: "@btn" });
  });
});

describe("what is wrong with a file", () => {
  const cases: readonly [string, unknown, RegExp][] = [
    ["a part that is not there", { a: { ready: "hand", at: "@uss" } }, /no such part\. Did you mean "@us"\?/],
    ["a part that senses nothing", { a: { ready: "hand", at: "@led" } }, /@led senses nothing.*Put it at @us/],
    ["a thing that does not fit", { a: { ready: "sun", at: "@us" } }, /a sun does not change the distance.*"hand", "wall" or "box"/],
    ["a tilt sensor", { a: { ready: "hand", at: "@tilt" } }, /leans the build itself/],
    ["a misspelled key", { a: { ready: "hand", at: "@us", form: 1 } }, /has no "form"\. Did you mean "from"\?/],
    ["a value past the sensor's reach", { a: { ready: "hand", at: "@us", from: 0, to: 1 } }, /"from" is 0, and @us senses from 0\.02 to 4 m/],
    ["an input that is not there", { a: { ...DOOR, sets: { input: "@us.dist", from: 0, to: 1 } } }, /Did you mean "@us\.distance"\?/],
    ["no movement", { a: { ...DOOR, moves: undefined } }, /"moves" is missing.*"line"/],
    ["the same value at both ends", { a: { ...DOOR, sets: { input: "@us.distance", from: 1, to: 1 } } }, /it changes nothing/],
    ["a way through a part", { a: { ...DOOR, moves: { line: [[-10, 0, 0], [110, 0, 0]] } } }, /it stands inside @us at its first end/],
    ["a shape below the bench", { a: { ...DOOR, moving: [{ box: [4, 30, 30] }] } }, /below the bench/],
    ["a thing its own walls hide", { a: { ...DOOR, still: [{ box: [160, 80, 3], at: [60, 0, 60] }, { box: [160, 3, 60], at: [60, 40, 30] }, { box: [160, 3, 60], at: [60, -40, 30] }] } }, /can't be grabbed at its first end/],
    ["a thing too small to hold", { a: { ...DOOR, moving: [{ ball: 1, at: [0, 0, 5] }] } }, /can't be grabbed: what moves is 1 mm large/],
    ["a start outside its ends", { a: { ready: "hand", at: "@us", from: 0.03, to: 0.5 } }, /starts @us\.distance at 1/],
    ["two for one input", { a: DOOR, b: { ready: "hand", at: "@us", from: 0.03, to: 1 } }, /"a" sets @us\.distance too/],
  ];
  it.each(cases)("says what would be right for %s", (_, things, says) => {
    expect(read(things).says.join("\n")).toMatch(says);
  });
  it("names the line it cannot read", () => {
    expect(read('// a hand\n{\n  "format": 1,\n  "things": { "a" 1 }\n}').says[0]).toMatch(/^line 4: /);
  });
  it("says what the scene has to declare", () => {
    expect(read({ sun: { ready: "sun", at: "@ldr" } }, false).says[0]).toMatch(/Add "world": \{ "light": 300 \} to scene\.jsonc/);
  });
  it("reads comments and trailing commas", () => {
    expect(read('{ "format": 1, /* one */ "things": { "hand": { "ready": "hand", "at": "@us", "from": 0.03, "to": 1, }, }, }').says).toEqual([]);
  });
});

describe("the room a thing takes", () => {
  it("is measured without moving the thing", () => {
    const base = new Matrix4().makeTranslation(10, 0, 0);
    const [door] = read({ door: DOOR }).things;
    const thing = { pose: () => base, moving: [...(door?.moving ?? []), ...(door?.moving ?? [])] };
    const [first, second] = solidsAt(thing, 0);
    expect(second).toEqual(first);
    expect(base).toEqual(new Matrix4().makeTranslation(10, 0, 0));
  });
});
