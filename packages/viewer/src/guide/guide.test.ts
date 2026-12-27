// @vitest-environment happy-dom

import { Group, Mesh, Vector3 } from "three";
import { expect, test } from "vitest";
import type { SceneMessage } from "../protocol";
import { builtAlready, builtBefore, goOnAt, type Guide, guideFits, keepStep, keptStep, leftOver, marksOf } from "./guide";
import { LooseWire, schedule, wireMove } from "./motion";
import { layout } from "./tags";

const wire = (between: [string, string]) => ({ between, colour: "#d12b2b", called: "Red", ends: [{ say: "a1" }, { on: "screen", say: "VCC" }] as const });
const scene = {
  instances: [],
  wires: [],
  built: {
    instances: [{ path: "nano" }, { path: "lcd" }],
    wires: [
      {
        between: ["lcd.VCC", "bb.a1"],
        ends: [
          { at: [40, 5, 0], axis: [-1, 0, 0] },
          { at: [0, 8, 0], axis: [0, 1, 0] },
        ],
        points: [[40, 5, 0], [20, 30, 0], [0, 8, 0]],
      },
    ],
  },
} as unknown as SceneMessage;
const guide = {
  title: "Test",
  steps: [
    { title: "The board", parts: ["nano", "lcd"], wires: [] },
    { title: "Power", parts: [], wires: [wire(["bb.a1", "lcd.VCC"])] },
  ],
} as unknown as Guide;

test("a guide shows only while the scene has every part and wire it names", () => {
  expect(guideFits(scene, guide)).toBe(true);
  expect(guideFits(scene, { ...guide, steps: [{ title: "Gone", parts: ["btn1"], wires: [] }] })).toBe(false);
  expect(guideFits(scene, { ...guide, steps: [{ title: "Moved", parts: [], wires: [wire(["bb.a2", "lcd.VCC"])] }] })).toBe(false);
});

test("a name stands at its own end, whichever way round the scene has the wire", () => {
  const marks = marksOf(scene, guide.steps[1] as Guide["steps"][number]);
  expect(marks.map(({ say, at, loose }) => [say, at.x, loose])).toEqual([
    ["VCC", 40, true],
    ["a1", 0, false],
  ]);
});

test("a wire on its way in keeps its ends together and lands where the scene has it", () => {
  const drawn = scene.built.wires[0] as unknown as ConstructorParameters<typeof LooseWire>[0];
  const loose = new LooseWire(drawn, new Group(), new Mesh(), [new Group(), new Group()]);
  const { moves, landed } = schedule([(at) => wireMove("wire 0", loose, at)]);
  moves[0]?.place(landed + 1);
  expect(loose.ends.map(({ at }) => at.toArray().map(Math.round))).toEqual([[40, 5, 0], [0, 8, 0]]);
  expect(moves[0]?.lands.every((at) => at > 0 && at <= landed)).toBe(true);
});

test("neighbours' names stand in the order of their holes and cover no other", () => {
  const spot = (say: string, x: number) => ({ mark: { id: say, say, at: new Vector3(), way: new Vector3(), piece: "p", loose: false }, full: true, show: 1, pulse: 2, x, y: 200, dx: 0, dy: 1, far: false });
  const tags = layout([spot("back + rail", 210), spot("j4", 200), spot("back − rail", 218)], { x: 0, y: 0, width: 600, height: 500 }, 3);
  expect(tags.map(({ mark }) => mark.say)).toEqual(["j4", "back + rail", "back − rail"]);
  for (const [k, tag] of tags.entries()) {
    const next = tags[k + 1];
    if (next !== undefined) expect(next.cx - tag.cx).toBeGreaterThanOrEqual((next.width + tag.width) / 2);
  }
});

test("the step a person left at is kept, and one the guide no longer has is not", () => {
  expect(keptStep(guide)).toBe(0);
  keepStep(guide, 2);
  expect(keptStep(guide)).toBe(2);
  // One past the last step is a build that is done.
  keepStep(guide, 3);
  expect(keptStep(guide)).toBe(3);
  expect(keptStep({ ...guide, steps: guide.steps.slice(0, 1) })).toBe(0);
});

test("a guide that leaves out a part or a wire of the scene does not fit it", () => {
  const more = { ...scene, built: { ...scene.built, instances: [...scene.built.instances, { path: "btn1" }] } } as unknown as SceneMessage;
  expect(guideFits(more, guide)).toBe(false);
  expect(guideFits(scene, { ...guide, steps: guide.steps.slice(0, 1) })).toBe(false);
});

test("steps for a changed circuit go on with what stands on the desk", () => {
  const [board, power] = guide.steps as [Guide["steps"][number], Guide["steps"][number]];
  const button = { title: "The button", parts: ["btn1"], wires: [] };
  const last = { title: "The end", parts: ["led"], wires: [] };
  const old = { ...guide, steps: [board, power, last] };
  const next = { ...guide, steps: [board, button, power, last] };
  // On step 3, the board and its power are built and the lamp is not.
  const has = builtBefore(old, 3);
  expect(goOnAt(next, has)).toBe(2);
  expect(next.steps.map((step) => builtAlready(step, has))).toEqual([true, false, true, false]);
  expect(leftOver(old, next, has)).toEqual([]);
  expect(leftOver(old, { ...guide, steps: [board, button, last] }, has)).toEqual(["the red wire from a1 to screen VCC"]);
});
