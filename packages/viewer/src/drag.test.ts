// @vitest-environment happy-dom

import { BoxGeometry, Group, Mesh, MeshStandardMaterial, PerspectiveCamera, Vector3 } from "three";
import { expect, test } from "vitest";
import { controlAt, controlsOf, cornerOf } from "./controls";
import { turnBy, tiltBy } from "./drag";
import { type DrawnScene, drawScene } from "./draw";
import { poseFrame } from "./pose";
import type { BuiltInstance, BuiltSlider, BuiltTurn, LiveParam, SceneMessage } from "./protocol";

const deg = Math.PI / 180;

/** A part whose model is one 10 mm cap on a base, in mm. */
function model(cap: string): Group {
  const group = new Group();
  for (const [name, size, z] of [["base", 12, 2], [cap, 10, 9]] as const) {
    const mesh = new Mesh(new BoxGeometry(size, size, name === "base" ? 4 : 10), new MeshStandardMaterial());
    mesh.name = name;
    // The cap turns about its foot.
    if (name === cap) mesh.geometry.translate(0, 0, 5);
    mesh.position.z = name === cap ? 4 : z;
    group.add(mesh);
  }
  return group;
}

const live = (ref: LiveParam["ref"]): LiveParam => ({ ref, unit: "1", min: 0, max: 1, start: 0.5 });
const turn = (more: Partial<BuiltTurn>): BuiltTurn => ({ owner: 0, instance: 0, node: "cap", axis: [0, 0, -1], per: 300 * deg, zero: -150 * deg, channel: 0, horn: false, value: 0.5, ...more });
const instance = (path: string, pressable = false): BuiltInstance => ({ path, part: "one", matrix: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], pressable });

function drawn(instances: BuiltInstance[], turns: BuiltTurn[], params: LiveParam[], sliders: BuiltSlider[] = []): { message: SceneMessage; built: DrawnScene } {
  const message = {
    parts: { one: { model: "one.glb" } },
    params,
    channels: { pins: [], leds: [], switches: ["@joy.sw"], pixels: [], horns: [] },
    built: { instances, slides: [], sliders, turns, wires: [], boxes: [] },
  } as unknown as SceneMessage;
  const built = drawScene(message, new Map([["one.glb", model("cap")]]));
  built.root.updateMatrixWorld(true);
  return { message, built };
}

/** A camera 100 mm over the part, 400 px across, looking down with the scene's far side up. */
function eye() {
  const canvas = document.createElement("canvas");
  canvas.getBoundingClientRect = () => ({ left: 0, top: 0, width: 400, height: 400 }) as DOMRect;
  const camera = new PerspectiveCamera(40, 1, 1, 1000);
  camera.position.set(0, 100, 0);
  camera.up.set(0, 0, -1);
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld(true);
  return { canvas, camera };
}

test("a potentiometer turns with a drag to the right or round it, and stops at its ends", () => {
  const { built } = drawn([instance("pot1")], [turn({})], [live("@pot1.position")]);
  const [dial] = built.dials;
  if (dial === undefined) throw new Error("no dial");
  expect([dial.name, dial.press]).toEqual(["pot1", undefined]);
  const top = new Vector3(0, 14, 0);
  const straight = turnBy(eye(), dial, 0.5, top, 200, 200);
  // 6 px begin the drag, and 1.5 degrees a px are a hundredth each 2 px.
  expect(straight(226, 200)).toEqual([0.6]);
  expect(straight(900, 200)).toEqual([1]);
  expect(straight(880, 200)).toEqual([0.9]);
  // A quarter turn clockwise, from its far side to its right.
  const round = turnBy(eye(), dial, 0.5, top, 200, 160);
  expect(round(228, 172)).toEqual([0.65]);
  expect(round(240, 200)).toEqual([0.8]);
});

test("a joystick's cap follows the drag on both axes at once and stops at its round edge", () => {
  const tilt = (axis: [number, number, number], channel: number) => turn({ node: "cap", instance: 1, axis, channel, per: 46 * deg, zero: -23 * deg, spring: true });
  const { message, built } = drawn([instance("joy"), instance("joy.sw", true)], [tilt([0, 1, 0], 0), tilt([1, 0, 0], 1)], [live("@joy.x.position"), live("@joy.y.position")]);
  expect(built.dials).toEqual([]);
  const [stick] = built.sticks;
  if (stick === undefined) throw new Error("no stick");
  expect([stick.name, stick.press, stick.spring]).toEqual(["joy", "@joy.sw", true]);
  const drag = tiltBy(eye(), stick, [0.5, 0.5], 200, 200);
  // Right leans it toward +X, which a turn right-handed about +Y raises.
  expect(drag(230, 200)).toEqual([0.75, 0.5]);
  expect(drag(600, 200)).toEqual([1, 0.5]);
  // Away leans it toward +Y, which a turn right-handed about +X lowers.
  const away = tiltBy(eye(), stick, [0.5, 0.5], 200, 200);
  expect(away(200, 0)).toEqual([0.5, 0]);
  const both = away(500, -100);
  expect(Math.hypot((both[0] as number) - 0.5, (both[1] as number) - 0.5)).toBeCloseTo(0.5, 1);
  // The cap and the switch under it are one thing to touch, and hover says all it does.
  const controls = controlsOf(message, built);
  expect(controls.map(({ ref, does, press }) => [ref, does, press])).toEqual([["@joy", "Tilt or press joy", "@joy.sw"]]);
  expect(controlAt(controls, stick.node)?.ref).toBe("@joy");
});

test("a board's reset and boot buttons wear no mark, and the scene's own button does", () => {
  const { message, built } = drawn([instance("board"), instance("board.sw_boot", true), instance("board.sw_reset", true), instance("btn1", true)], [], []);
  expect(controlsOf(message, built).map(({ ref }) => ref)).toEqual(["@btn1"]);
});

test("the corners of a mark stand clear of the corners of what it goes around", () => {
  // A keypad 60 mm wide with 1.5 mm of room, and one 6 mm button.
  for (const [half, inside] of [[31.5, 30], [3.4, 3]] as const) {
    const corner = cornerOf([half, half], [inside, inside]);
    const clear = corner - Math.SQRT2 * (corner - (half - inside));
    expect(clear).toBeGreaterThanOrEqual((half - inside) / 2 - 1e-9);
  }
});

test("a slider's knob stands where its param says, and all of its part is one control", () => {
  const param: LiveParam = { ref: "@sw1.position", unit: "1", min: 1, max: 3, step: 2, start: 1 };
  const slider: BuiltSlider = { instance: 0, node: "cap", delta: [2, 0, 0], min: 1, max: 3, channel: 0, value: 1 };
  const { message, built } = drawn([instance("sw1")], [], [param], [slider]);
  const cap = built.root.getObjectByName("cap") as Mesh;
  const marked = () => controlsOf(message, built).map(({ kind, ref, does, place }) => [kind, ref, does, ...place.middle.toArray().map(Math.round), ...place.half]);
  poseFrame(built, null, [], []);
  expect(cap.position.x).toBe(-1);
  const mark = marked();
  // The mark goes around both ends of the way.
  expect(mark).toEqual([["slider", "@sw1", "Slide sw1", 0, 14, 0, 6, 5]]);
  poseFrame(built, { params: [3], led_a: [], switches: [], pixel_rgb: [] } as never, [], []);
  expect(cap.position.x).toBe(1);
  expect(marked()).toEqual(mark);
  const base = built.root.getObjectByName("base") as Mesh;
  for (const mesh of [cap, base]) expect(controlAt(controlsOf(message, built), mesh)?.ref).toBe("@sw1");
});
