// The things a person takes hold of around a build, as `things.jsonc` beside its scene says them.
// A thing is one of the ready-made ones, or one made of simple shapes. Both come out the same: a way
// to go, from 0 to 1, and an input that follows it. What is wrong with the file comes out as
// sentences that say what would be right.
//
// Everything here is in the scene's own frame: mm, z up, and z = 0 on the bench.

import { Box3, Euler, Matrix4, Quaternion, Vector3 } from "three";
import { lens } from "./camera-frame";
import { readJsonc } from "./jsonc";
import type { Command, SceneMessage, Vec3, WorldName } from "./protocol";
import { framesOf, type Sensor, type Senses, sensorsOf } from "./senses";
import { blocks, boundsOf, meet, type Solid, solidOf, solidOfBox } from "./solid";
import { formatValue, stepOf } from "./world";

export const READY = ["hand", "sun", "wall", "box"] as const;
export type Ready = (typeof READY)[number];

/** One simple shape, in the frame of what holds it. */
export interface Shape {
  readonly kind: "box" | "cylinder" | "ball" | "plate" | "text";
  readonly size: Vec3;
  readonly at: Matrix4;
  /** CSS text, `wood`, `dark wood` or `glass`. */
  readonly color: string;
  readonly round: number;
  readonly text?: string;
  readonly ink: string;
}

/** What `orbe set` or `orbe press` changes. */
export interface Input {
  /** As the file and `orbe set` call it: `@us.distance`, `light` or `@btn`. */
  readonly name: string;
  readonly from: "params" | "world" | "switches";
  readonly channel: number;
  readonly yes: boolean;
  readonly min: number;
  readonly max: number;
  readonly step: number;
  readonly start: number;
  readonly unit: string;
  readonly log: boolean;
  readonly command: (value: number) => Command;
}

export interface Thing {
  readonly name: string;
  readonly ready: Ready | null;
  readonly input: Input;
  /** The input's value at both ends of the way. */
  readonly from: number;
  readonly to: number;
  /** The input is true while the thing moves, and `from` and `to` say nothing. */
  readonly whileMoving: boolean;
  /** It rests at one of the two ends only. */
  readonly snaps: boolean;
  readonly still: readonly Shape[];
  readonly moving: readonly Shape[];
  /** Where what moves stands, a share of the way along. */
  readonly pose: (share: number) => Matrix4;
  readonly base: Matrix4;
  readonly value: (share: number) => number;
  readonly share: (value: number) => number;
  readonly handle: "slider" | "ball" | null;
  /** The left end of its slider, on the bench. */
  readonly rail: Vector3 | null;
}

/** Something to put right. A thing with a `fatal` one is not drawn. */
export interface Problem {
  readonly thing: string | null;
  readonly says: string;
  readonly fatal: boolean;
}
export const problemText = ({ thing, says }: Problem): string => (thing === null ? says : `${thing}: ${says}`);

export interface Things {
  readonly things: readonly Thing[];
  readonly problems: readonly Problem[];
}

export const RAIL_MM = 80;
/** How far a ready-made thing goes on the bench, at the most. Far distances are drawn closer. */
const WAY_MM = 130;
const TRUE_MM = 40;
/** How far away something `m` metres off is drawn: true for the first 4 cm, then one more step of 28 mm for
 * each doubling. */
const drawn = (m: number) => (1000 * m <= TRUE_MM ? 1000 * m : TRUE_MM * (1 + Math.log((1000 * m) / TRUE_MM)));
const undrawn = (mm: number) => (mm <= TRUE_MM ? mm : TRUE_MM * Math.exp(mm / TRUE_MM - 1)) / 1000;

class Wrong extends Error {}
const wrong = (says: string): never => {
  throw new Wrong(says);
};

/** The word of `all` that `word` most likely means, if any is close. */
function meant(word: string, all: readonly string[]): string | undefined {
  const far = (a: string, b: string) => {
    let row = Array.from({ length: b.length + 1 }, (_, k) => k);
    for (let i = 1; i <= a.length; i += 1) row = row.reduce<number[]>((next, _, j) => (next.push(j === 0 ? i : Math.min((row[j] as number) + 1, (next[j - 1] as number) + 1, (row[j - 1] as number) + (a[i - 1] === b[j - 1] ? 0 : 1))), next), []);
    return row[b.length] as number;
  };
  // The start of a name stands for it.
  const whole = word.length > 2 ? all.filter((each) => each.toLowerCase().startsWith(word.toLowerCase())) : [];
  if (whole.length === 1) return whole[0];
  const [best] = all.map((each) => [far(word.toLowerCase(), each.toLowerCase()), each] as const).sort((a, b) => a[0] - b[0]);
  return best !== undefined && best[0] <= Math.max(2, word.length / 3) ? best[1] : undefined;
}
const listed = (all: readonly string[]) => (all.length === 0 ? "none" : all.length === 1 ? (all[0] as string) : `${all.slice(0, -1).join(", ")} or ${all.at(-1)}`);
const quoted = (all: readonly string[]) => listed(all.map((each) => `"${each}"`));

type Fields = Readonly<Record<string, unknown>>;
const isFields = (value: unknown): value is Fields => typeof value === "object" && value !== null && !Array.isArray(value);
function only(value: unknown, where: string, known: readonly string[]): Fields {
  if (!isFields(value)) return wrong(`${where} is ${JSON.stringify(value) ?? "missing"}, and it has to be an object with ${quoted(known)}.`);
  for (const key of Object.keys(value)) {
    if (known.includes(key)) continue;
    const near = meant(key, known);
    wrong(`${where} has no "${key}". ${near === undefined ? `It takes ${quoted(known)}.` : `Did you mean "${near}"?`}`);
  }
  return value;
}
const isNumbers = (value: unknown, long: number): value is number[] => Array.isArray(value) && value.length === long && value.every((each) => typeof each === "number" && Number.isFinite(each));
function numbers(value: unknown, where: string, like: string, long = 3): number[] {
  return isNumbers(value, long) ? value : wrong(`${where} is ${JSON.stringify(value) ?? "missing"}, and it has to be ${long} numbers, such as ${like}.`);
}
const lengths = (value: unknown, where: string, like: string, long: number) => {
  const all = numbers(value, where, like, long);
  return all.every((each) => each > 0) ? all : wrong(`${where} is ${JSON.stringify(value)}, and each length has to be more than 0 mm.`);
};
const DEG = Math.PI / 180;
const turned = ([x, y, z]: readonly number[]) => new Quaternion().setFromEuler(new Euler((x as number) * DEG, (y as number) * DEG, (z as number) * DEG, "ZYX"));
const placed = (at: readonly number[], turn: readonly number[]) => new Matrix4().compose(new Vector3(...at), turned(turn), new Vector3(1, 1, 1));

const KINDS = ["box", "cylinder", "ball", "plate", "text"] as const;
const COLORS = ["wood", "dark wood", "glass"];
const isColor = (value: unknown): value is string => typeof value === "string" && (COLORS.includes(value) || /^#[0-9a-f]{6}$/i.test(value));

function shapeOf(value: unknown, where: string): Shape {
  const all = only(value, where, [...KINDS, "at", "turn", "color", "round", "size", "ink"]);
  const kinds = KINDS.filter((kind) => all[kind] !== undefined);
  // A plate may carry a text.
  const kind = kinds.length === 2 && kinds[0] === "plate" && kinds[1] === "text" ? "plate" : kinds.length === 1 ? (kinds[0] as Shape["kind"]) : wrong(`${where} has ${kinds.length === 0 ? "no shape" : quoted(kinds)}. Give it one of ${quoted(KINDS)}.`);
  const at = all.at === undefined ? [0, 0, 0] : numbers(all.at, `${where}.at`, "[0, 0, 10]");
  const turn = all.turn === undefined ? [0, 0, 0] : numbers(all.turn, `${where}.turn`, "[0, 0, 90], in degrees");
  for (const key of ["color", "ink"]) if (all[key] !== undefined && !isColor(all[key])) wrong(`${where}.${key} is ${JSON.stringify(all[key])}. Write it as "#c0392b", or as ${quoted(COLORS)}.`);
  const text = all.text;
  if (text !== undefined && (typeof text !== "string" || text.trim() === "" || text.length > 24)) wrong(`${where}.text has to be 1 to 24 letters.`);
  const high = all.size === undefined ? 8 : typeof all.size === "number" && all.size > 0 ? all.size : wrong(`${where}.size is ${JSON.stringify(all.size)}, and it has to be how tall the letters are, in mm.`);
  const size = ((): number[] => {
    if (kind === "box") return lengths(all.box, `${where}.box`, "[30, 20, 10], its x, y and z in mm", 3);
    if (kind === "ball") {
      const wide = typeof all.ball === "number" && all.ball > 0 ? all.ball : wrong(`${where}.ball is ${JSON.stringify(all.ball)}, and it has to be how wide the ball is, in mm.`);
      return [wide, wide, wide];
    }
    if (kind === "cylinder") {
      const [wide, long] = lengths(all.cylinder, `${where}.cylinder`, "[10, 30], how wide and how long it is in mm", 2) as [number, number];
      return [wide, wide, long];
    }
    if (kind === "plate") return [...lengths(all.plate, `${where}.plate`, "[40, 20], its x and y in mm", 2), 1];
    return [(text as string).length * high * 0.62, high, 0.2];
  })();
  const round = all.round === undefined ? Math.min(1, Math.min(...size) / 4) : typeof all.round === "number" && all.round >= 0 ? Math.min(all.round, Math.min(...size) / 2) : wrong(`${where}.round is ${JSON.stringify(all.round)}, and it has to be a length in mm.`);
  return { kind, size: size as unknown as Vec3, at: placed(at, turn), color: (all.color as string | undefined) ?? (kind === "text" ? "#22252b" : "wood"), round, ...(text === undefined ? {} : { text: text as string }), ink: (all.ink as string | undefined) ?? "#22252b" };
}
function shapesOf(value: unknown, where: string): readonly Shape[] {
  if (value === undefined) return [];
  return Array.isArray(value) ? value.map((each, k) => shapeOf(each, `${where}[${k}]`)) : wrong(`${where} has to be a list of shapes, such as [{ "box": [30, 20, 10] }].`);
}

/** Every input of the scene a thing may change, by the name `orbe set` and `orbe press` use. */
export function inputsIn(scene: SceneMessage): ReadonlyMap<string, Input> {
  const all: Input[] = [];
  for (const [channel, param] of (scene.params ?? []).entries()) {
    const { ref, bool = false, unit, start } = param;
    const step = bool ? 1 : stepOf(param);
    // A param with no ends goes on and on, such as an encoder's detents.
    const [min, max] = bool ? [0, 1] : [param.min ?? (param.above === undefined ? Number.NEGATIVE_INFINITY : param.above + step), param.max ?? (param.below === undefined ? Number.POSITIVE_INFINITY : param.below - step)];
    all.push({ name: ref, from: "params", channel, yes: bool, min, max, step, start, unit: unit === "1" ? "" : unit, log: false, command: (value) => ({ cmd: "set", ref, value: bool ? value >= 0.5 : value }) });
  }
  for (const [channel, { name, min, max, scale, start, unit }] of (scene.world ?? []).entries()) {
    all.push({ name, from: "world", channel, yes: false, min, max, step: scale.kind === "linear" ? scale.step : 1, start, unit, log: scale.kind === "log", command: (value) => ({ cmd: "set", quantity: name, value }) });
  }
  for (const [channel, ref] of scene.channels.switches.entries()) {
    all.push({ name: ref, from: "switches", channel, yes: true, min: 0, max: 1, step: 1, start: 0, unit: "", log: false, command: (value) => (value >= 0.5 ? { cmd: "press", ref } : { cmd: "release", ref }) });
  }
  return new Map(all.map((each) => [each.name, each]));
}

const WORLD: Readonly<Record<WorldName, string>> = { light: "300", temperature: "21", humidity: "50", pressure: "101325" };
const isWorld = (name: string): name is WorldName => name in WORLD;

/** What stands on the bench, and where its sensors are. */
export class Bench {
  readonly frames: ReadonlyMap<string, Matrix4>;
  readonly sensors: readonly Sensor[];
  readonly inputs: ReadonlyMap<string, Input>;
  /** What the parts and the wires take up, with the name of each. */
  readonly taken: readonly { readonly name: string; readonly solid: Solid; readonly min: Vector3; readonly max: Vector3 }[];
  readonly all = new Box3();
  private readonly boxes = new Map<string, Box3>();

  constructor(scene: SceneMessage, senses: Senses) {
    const { boxes, wires } = scene.built;
    const own = boxes.slice(0, boxes.length - wires.length).map(({ min, max }) => new Box3().setFromPoints([new Vector3(min[0], -min[2], min[1]), new Vector3(max[0], -max[2], max[1])]));
    const floor = Math.min(...own.map(({ min }) => min.z));
    const down = new Matrix4().makeTranslation(0, 0, -floor);
    this.frames = new Map([...framesOf(scene)].map(([path, frame]) => [path, frame.premultiply(down)]));
    this.sensors = sensorsOf(scene, senses).map((sensor) => ({ ...sensor, eye: sensor.eye.clone().setZ(sensor.eye.z - floor) }));
    this.inputs = inputsIn(scene);
    this.floor = floor;
    const taken: { name: string; solid: Solid; min: Vector3; max: Vector3 }[] = [];
    const add = (name: string, solid: Solid) => taken.push({ name, solid, ...boundsOf(solid) });
    const drawing = scene.instances.filter(({ part, children }) => scene.parts[part]?.model != null || children.length > 0);
    for (const [k, box] of own.entries()) {
      box.translate(new Vector3(0, 0, -floor));
      this.all.union(box);
      const name = drawing.length === own.length ? (drawing[k]?.name as string) : "";
      this.boxes.set(name, box);
      add(name === "" ? "a part" : `@${name}`, solidOfBox(box.min, box.max));
    }
    for (const { points, between } of wires) {
      for (let k = 0; k + 1 < points.length; k += 1) {
        const [a, b] = [points[k], points[k + 1]].map((at) => new Vector3((at as Vec3)[0], -(at as Vec3)[2], (at as Vec3)[1] - floor)) as [Vector3, Vector3];
        const long = a.distanceTo(b);
        if (long < 0.01) continue;
        const frame = new Matrix4().compose(a.clone().add(b).multiplyScalar(0.5), new Quaternion().setFromUnitVectors(new Vector3(1, 0, 0), b.clone().sub(a).normalize()), new Vector3(1, 1, 1));
        add(`the wire from ${between[0]} to ${between[1]}`, solidOf(frame, [long, 1.6, 1.6]));
      }
    }
    this.taken = taken;
  }
  /** Where the bench lies in the scene's own z. */
  readonly floor: number;

  boxOf(path: string): Box3 | undefined {
    return this.boxes.get(path.split(".")[0] as string);
  }

  /** The first thing on the bench that `solids` run into. */
  hit(solids: readonly Solid[]): string | null {
    for (const solid of solids) {
      const { min, max } = boundsOf(solid);
      for (const each of this.taken) {
        if (min.x > each.max.x || max.x < each.min.x || min.y > each.max.y || max.y < each.min.y || min.z > each.max.z || max.z < each.min.z) continue;
        if (meet(solid, each.solid)) return each.name;
      }
      if (min.z < -0.6) return "the bench";
    }
    return null;
  }
}

/** The shapes as they stand with what moves `share` of the way along. */
export const solidsAt = (thing: Pick<Thing, "pose" | "moving">, share: number): Solid[] => thing.moving.map(({ at, size }) => solidOf(thing.pose(share).clone().multiply(at), size));
const stillSolids = ({ base, still }: Thing) => still.map(({ at, size }) => solidOf(base.clone().multiply(at), size));

const tidy = (input: Input, value: number) => {
  if (input.yes) return value >= 0.5 ? 1 : 0;
  const near = input.log ? Number(value.toPrecision(2)) : Number((Math.round(value / input.step) * input.step).toPrecision(9));
  return Math.max(input.min, Math.min(input.max, near));
};

type Curve = { readonly value: (share: number) => number; readonly share: (value: number) => number };
const clamp = (value: number) => Math.max(0, Math.min(1, value));
/** How the input runs between both ends: evenly, or for the light in equal times as much. */
function curveOf(input: Input, from: number, to: number, far = false): Curve {
  const [on, off] = far ? [drawn, undrawn] : input.log ? [(value: number) => Math.log(Math.max(1, value)), Math.exp] : [(value: number) => value, (value: number) => value];
  const [a, b] = [on(from), on(to)];
  return {
    value: (share) => (share <= 0 ? from : share >= 1 ? to : tidy(input, off(a + (b - a) * share))),
    share: (value) => (a === b ? 0 : clamp((on(value) - a) / (b - a))),
  };
}

const UP = new Vector3(0, 0, 1);
/** What a ready-made thing takes up, in its own frame: +y goes away from the sensor, and the arm of a
 * hand goes along +z. */
const SOLIDS: Readonly<Record<Ready, { readonly size: Vec3; readonly at: Vec3 }>> = {
  hand: { size: [32, 9, 72], at: [0, 4.6, -1] },
  sun: { size: [13, 13, 13], at: [0, 0, 0] },
  wall: { size: [66, 6, 46], at: [0, 3, 0] },
  box: { size: [34, 34, 34], at: [0, 17, 0] },
};
/** What each ready-made thing changes. */
const CHANGES: Readonly<Record<Ready, readonly string[]>> = { hand: ["distance", "light", "motion", "temperature"], sun: ["light"], wall: ["distance"], box: ["distance", "light", "motion"] };

/** The numbers a file gives for both ends, checked. */
function endsOf(all: Fields, where: string, input: Input, fallback?: readonly [number, number]): readonly [number, number] {
  return (["from", "to"] as const).map((key, k) => {
    const said = all[key];
    const name = `${where}${key}`;
    if (said === undefined) return input.yes ? k : (fallback?.[k] ?? wrong(`${name} is missing. Give the value of ${input.name} at ${k === 0 ? "the first" : "the second"} end${input.unit === "" ? "" : `, in ${input.unit}`}.`));
    if (input.yes) return typeof said === "boolean" ? Number(said) : wrong(`${name} is ${JSON.stringify(said)}, and ${input.name} is true or false.`);
    if (typeof said !== "number" || !Number.isFinite(said)) return wrong(`${name} is ${JSON.stringify(said)}, and it has to be a plain number${input.unit === "" ? "" : ` in ${input.unit}`}, such as ${formatValue(input.start)}.`);
    if (said < input.min || said > input.max) return wrong(`${name} is ${said}, and ${input.name} goes from ${formatValue(input.min)} to ${formatValue(input.max)}${input.unit === "" ? "" : ` ${input.unit}`}.`);
    return said;
  }) as unknown as readonly [number, number];
}

function handleOf(all: Fields): Thing["handle"] {
  const { handle } = all;
  return handle === undefined ? null : handle === "slider" || handle === "ball" ? handle : wrong(`"handle" is ${JSON.stringify(handle)}. It is "slider" or "ball", or left out.`);
}

/** The sensor or the part that `at` names. */
function refAt(at: unknown, bench: Bench): string {
  if (typeof at !== "string") return wrong(`"at" is ${JSON.stringify(at) ?? "missing"}, and it has to name a part, such as ${quoted(bench.sensors.slice(0, 1).map(({ path }) => `@${path}`)).replace("none", `"@us"`)}.`);
  const path = at.replace(/^@/, "");
  if (at.startsWith("@") && bench.frames.has(path)) return path;
  const names = [...bench.frames.keys()].filter((each) => !each.includes(".")).map((each) => `@${each}`);
  const near = meant(at, names);
  return wrong(`"at" is "${at}", and the scene has no such part. ${near === undefined ? `Its sensors are ${listed([...new Set(bench.sensors.map((each) => `@${each.path}`))])}.` : `Did you mean "${near}"?`}`);
}

function readyOf(name: string, all: Fields, bench: Bench): Thing {
  only(all, "a ready-made thing", ["ready", "at", "from", "to", "handle"]);
  const ready = READY.find((each) => each === all.ready) ?? wrong(`"ready" is ${JSON.stringify(all.ready)}. It is one of ${quoted(READY)}.`);
  const path = refAt(all.at, bench);
  // A board's sensor is the chip on it.
  const near = bench.sensors.filter((each) => each.path === path || each.path.startsWith(`${path}.`));
  if (near.length === 0) wrong(`@${path} senses nothing in the room, so a ${ready} there changes nothing. ${bench.sensors.length === 0 ? "No part of this scene does." : `Put it at ${listed([...new Set(bench.sensors.map((each) => `@${each.path}`))])}.`}`);
  if (near.every(({ sense }) => sense.by === "leaning")) wrong(`@${path} feels how the build is held, and a person leans the build itself. It needs no thing, so leave this one out.`);
  const sensor = near.find(({ sense }) => CHANGES[ready].includes(sense.what));
  if (sensor === undefined) {
    const what = near[0]?.sense.what as string;
    const fits = READY.filter((each) => CHANGES[each].includes(what));
    return wrong(`a ${ready} does not change the ${what} that @${path} senses. ${fits.length === 0 ? "No ready-made thing does." : `${fits.length === 1 ? "What does is" : "What do are"} ${quoted(fits)}.`}`);
  }
  const { sense, eye, looks } = sensor;
  const input = bench.inputs.get(sensor.input) ?? (sense.world === undefined ? wrong(`${sensor.input} is no live input of this scene.`) : wrong(`the scene has no ${sense.world}. Add "world": { "${sense.world}": ${WORLD[sense.world]} } to scene.jsonc.`));
  const up = looks.z > 0.7;
  if (ready === "wall" && up) wrong(`@${path} looks up, and a wall stands on the bench. Use "hand" or "box".`);
  const whileMoving = sense.reads === "movement";
  if (whileMoving && (all.from !== undefined || all.to !== undefined)) wrong(`leave out "from" and "to": ${input.name} is true while the ${ready} moves, and false once it stands still.`);
  const [least, most] = sense.reach ?? [input.min, input.max];
  const usual: readonly [number, number] = whileMoving ? [0, 1] : sense.what === "distance" ? [least, most] : ready === "sun" ? [input.min, input.max] : sense.what === "light" ? [5, input.start] : [34, input.start];
  const [from, to] = endsOf(all, "", input, usual);
  if (sense.reach !== undefined && !whileMoving) for (const [key, value] of [["from", from], ["to", to]] as const) if (value < least || value > most) wrong(`"${key}" is ${value}, and @${path} senses from ${least} to ${most}${input.unit === "" ? "" : ` ${input.unit}`}.`);
  const rest = { name, ready, input, from, to, whileMoving, snaps: false, still: [], handle: handleOf(all), base: new Matrix4(), rail: null };
  if (ready === "sun") {
    const { min, max } = bench.all;
    const wide = Math.max(62, (max.x - min.x) * 0.4);
    const middle = new Vector3((min.x + max.x) / 2, max.y + 16, 12);
    const high = Math.max(max.z + 12, wide * 0.72);
    const moving: Shape[] = [{ kind: "ball", size: SOLIDS.sun.size, at: new Matrix4(), color: "wood", round: 0, ink: "" }];
    // It rises on the left and stands highest a little right of the middle.
    const pose = (share: number) => new Matrix4().makeTranslation(middle.x - wide * Math.cos((share * 2 * Math.PI) / 3), middle.y, middle.z + high * Math.sin((share * 2 * Math.PI) / 3));
    return { ...rest, moving, pose, ...curveOf(input, from, to) };
  }
  const far = sense.what === "distance";
  const curve = whileMoving ? { value: () => 0, share: () => 0 } : curveOf(input, from, to, far);
  const [near_, long] = far ? [Math.min(drawn(from), drawn(to)), Math.min(WAY_MM, Math.abs(drawn(to) - drawn(from)))] : [6, 80];
  // The larger number is farther away, whichever end the file names first.
  const away = far && to < from ? (share: number) => 1 - share : (share: number) => share;
  const flat = new Vector3(looks.x, looks.y, 0);
  const side = up || flat.lengthSq() < 0.01 ? new Vector3(1, 0, 0) : new Vector3().crossVectors(UP, flat.normalize());
  const { size, at } = SOLIDS[ready];
  const make = (stretch: number, gap: number, arm: Vector3, lift: number): Pick<Thing, "pose" | "moving"> => {
    const tall = ready === "hand" || up ? (size[2] as number) : Math.max(size[2], eye.z - lift + 12);
    const basis = new Matrix4().makeBasis(new Vector3().crossVectors(looks, arm), looks, arm);
    const centre = eye.clone();
    if (ready !== "hand" && !up) centre.z = lift + tall / 2;
    else if (!up) centre.z += lift;
    const moving: Shape[] = [{ kind: "box", size: [size[0], size[1], tall], at: new Matrix4().makeTranslation(...at), color: "wood", round: 2, ink: "" }];
    const pose = (share: number) => {
      const spot = whileMoving ? centre.clone().addScaledVector(looks, near_ + 14 + gap).addScaledVector(side, (share - 0.5) * 110) : centre.clone().addScaledVector(looks, near_ + gap + long * stretch * away(share));
      return basis.clone().setPosition(spot);
    };
    return { moving, pose };
  };
  // Where nothing is in its way. A hand comes in from a side, and a wall and a box stand.
  const front = new Vector3(0, -1, 0);
  const arms = ready !== "hand" ? [up ? new Vector3(0, 1, 0) : UP] : up ? [front, side, side.clone().negate(), front.clone().negate()] : [side.clone().negate(), side];
  const lifts = up ? [0] : ready === "hand" ? [0, 3, 6, 9, 12] : [0, 9.5, 12, 16];
  for (const stretch of [1, 0.75, 0.55]) {
    for (const gap of [0, 4, 10, 18, 28, 38]) {
      for (const arm of arms) {
        for (const lift of lifts) {
          const made = make(stretch, gap, arm, lift);
          if (SHARES.every((share) => bench.hit(solidsAt(made, share)) === null)) return { ...rest, ...made, ...curve };
        }
      }
    }
  }
  return { ...rest, ...make(1, 0, arms[0] as Vector3, 0), ...curve };
}
const SHARES = Array.from({ length: 13 }, (_, k) => k / 12);

const AXES: Readonly<Record<string, Vec3>> = { x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1] };

function moveOf(value: unknown, base: Matrix4): { pose: Thing["pose"]; snaps: boolean } {
  const all = only(value, `"moves"`, ["line", "turn", "places", "about", "axis"]);
  const ways = ["line", "turn", "places"].filter((each) => all[each] !== undefined);
  if (ways.length !== 1) return wrong(`"moves" needs one of "line", "turn" or "places", and it has ${ways.length === 0 ? "none" : quoted(ways)}.`);
  if (all.turn === undefined && (all.about !== undefined || all.axis !== undefined)) wrong(`"about" and "axis" go with "turn", not with "${ways[0]}".`);
  const two = (said: unknown, name: string, like: string): [unknown, unknown] => (Array.isArray(said) && said.length === 2 ? (said as [unknown, unknown]) : wrong(`moves.${name} has to be two places, such as ${like}.`));
  if (all.turn !== undefined) {
    const [from, to] = numbers(all.turn, "moves.turn", "[0, 90], in degrees", 2) as [number, number];
    const about = new Vector3(...numbers(all.about, "moves.about", "[0, 0, 20], the point it turns about"));
    const axis = AXES[all.axis as string] ?? wrong(`moves.axis is ${JSON.stringify(all.axis) ?? "missing"}, and it has to be "x", "y" or "z".`);
    const turn = (share: number) => new Matrix4().makeRotationAxis(new Vector3(...axis), (from + (to - from) * share) * DEG);
    return { snaps: false, pose: (share) => base.clone().multiply(new Matrix4().makeTranslation(about)).multiply(turn(share)).multiply(new Matrix4().makeTranslation(about.clone().negate())) };
  }
  if (all.line !== undefined) {
    const [a, b] = two(all.line, "line", "[[20, 0, 0], [120, 0, 0]]").map((each, k) => new Vector3(...numbers(each, `moves.line[${k}]`, "[20, 0, 0]"))) as [Vector3, Vector3];
    return { snaps: false, pose: (share) => base.clone().multiply(new Matrix4().makeTranslation(a.clone().lerp(b, share))) };
  }
  const places = two(all.places, "places", `[[0, 0, 0], { "at": [40, 0, 0], "turn": [0, 0, 90] }]`).map((each, k) => {
    const name = `moves.places[${k}]`;
    if (Array.isArray(each)) return { at: new Vector3(...numbers(each, name, "[40, 0, 0]")), turn: new Quaternion() };
    const { at, turn = [0, 0, 0] } = only(each, name, ["at", "turn"]);
    return { at: new Vector3(...numbers(at, `${name}.at`, "[40, 0, 0]")), turn: turned(numbers(turn, `${name}.turn`, "[0, 0, 90], in degrees")) };
  });
  const [a, b] = places as [(typeof places)[0], (typeof places)[0]];
  return { snaps: true, pose: (share) => base.clone().multiply(new Matrix4().compose(a.at.clone().lerp(b.at, share), a.turn.clone().slerp(b.turn, share), new Vector3(1, 1, 1))) };
}

function ownOf(name: string, all: Fields, bench: Bench): Thing {
  only(all, "a thing", ["at", "still", "moving", "moves", "sets", "handle"]);
  const base = ((): Matrix4 => {
    if (Array.isArray(all.at)) return new Matrix4().makeTranslation(...(numbers(all.at, `"at"`, `[0, -40, 0], or a part such as "@us"`) as [number, number, number]));
    const path = refAt(all.at, bench);
    const sensor = bench.sensors.find((each) => each.path === path) ?? bench.sensors.find((each) => each.path.startsWith(`${path}.`));
    const centre = sensor?.eye ?? bench.boxOf(path)?.getCenter(new Vector3()) ?? new Vector3().setFromMatrixPosition(bench.frames.get(path) as Matrix4);
    const ahead = sensor === undefined ? new Vector3() : new Vector3(sensor.looks.x, sensor.looks.y, 0);
    if (ahead.length() < 0.5) ahead.set(1, 0, 0);
    ahead.normalize();
    return new Matrix4().makeBasis(ahead, new Vector3().crossVectors(UP, ahead), UP).setPosition(centre.x, centre.y, 0);
  })();
  const handle = handleOf(all);
  const [still, moving] = [shapesOf(all.still, "still"), shapesOf(all.moving, "moving")];
  if (moving.length === 0) wrong(`"moving" has no shape, so there is nothing to take hold of. List what moves, such as "moving": [{ "box": [30, 20, 10], "at": [0, 0, 5] }].`);
  const { pose, snaps } = moveOf(all.moves ?? wrong(`"moves" is missing. Say how it goes, such as "moves": { "line": [[20, 0, 0], [120, 0, 0]] }.`), base);
  const sets = only(all.sets, `"sets"`, ["input", "from", "to"]);
  const said = sets.input;
  const names = [...bench.inputs.keys()];
  const input =
    bench.inputs.get(said as string) ??
    (typeof said === "string" && isWorld(said)
      ? wrong(`the scene has no ${said}. Add "world": { "${said}": ${WORLD[said]} } to scene.jsonc.`)
      : wrong(`sets.input is ${JSON.stringify(said) ?? "missing"}, and the scene has no such input. ${typeof said === "string" && meant(said, names) !== undefined ? `Did you mean "${meant(said, names)}"?` : `It has ${quoted(names)}.`}`));
  if (/\.(accel|gyro)_[xyz]$/.test(input.name)) wrong(`${input.name} comes from how a person leans the build, so no thing can set it. Leave this one out.`);
  const whileMoving = sets.from === undefined && sets.to === undefined && bench.sensors.some((each) => each.input === input.name && each.sense.reads === "movement");
  const [from, to] = whileMoving ? [0, 1] : endsOf(sets, "sets.", input);
  const even = curveOf(input, from, to);
  // Between two places there is nothing in between.
  const curve = snaps ? { ...even, value: (share: number) => (share < 0.5 ? from : to) } : even;
  return { name, ready: null, input, from, to, whileMoving, snaps, still, moving, pose, base, handle, rail: null, ...(whileMoving ? { value: () => 0, share: () => 0 } : curve) };
}

/** Which way the page looks at the build first, from the build to the eye. */
function toEye(): Vector3 {
  const [tilt, azimuth] = [lens.tilt * DEG, lens.azimuth * DEG];
  return new Vector3(Math.sin(tilt) * Math.sin(azimuth), -Math.sin(tilt) * Math.cos(azimuth), Math.cos(tilt));
}
/** What a phone's page is wide, less its margins, in CSS px, and the least a finger finds and moves. */
const PHONE = 380;
const FIND_PX = 14;
const MOVE_PX = 40;

/** What is wrong with a thing that is drawn: where it stands, whether a hand gets to it, and whether it
 * does anything. */
function checked(thing: Thing, all: readonly Thing[], bench: Bench, wide: number): readonly string[] {
  const says: string[] = [];
  const { input, from, to, whileMoving } = thing;
  const held = thing.handle === "slider";
  if (!whileMoving && tidy(input, from) === tidy(input, to)) says.push(`it changes nothing: ${input.name} is ${formatValue(from)} at both ends. Make "from" and "to" differ${input.yes ? "" : ` by more than ${formatValue(input.step)}`}.`);
  const twin = all.find((each) => each.input.name === input.name);
  if (twin !== undefined && twin !== thing) says.push(`"${twin.name}" sets ${input.name} too, so the two pull against each other. Keep one of them.`);
  if (input.from === "world" && !bench.sensors.some((each) => each.input === input.name)) says.push(`it changes nothing: no part of this scene senses ${input.name}.`);
  const [low, high] = [Math.min(from, to), Math.max(from, to)];
  if (!whileMoving && (input.start < low || input.start > high)) says.push(`the scene starts ${input.name} at ${formatValue(input.start)}, and the thing goes from ${formatValue(from)} to ${formatValue(to)}, so it would show a wrong place. Start it between them in scene.jsonc, or widen "from" and "to".`);
  const stands = bench.hit(stillSolids(thing));
  if (stands !== null) says.push(stands === "the bench" ? "a still shape goes below the bench. The bench is z = 0, and \"at\" is a shape's middle, so raise it by half its height." : `a still shape stands inside ${stands}. Move it away from there.`);
  for (const [k, share] of SHARES.entries()) {
    const into = bench.hit(solidsAt(thing, share));
    if (into === null) continue;
    const where = k === 0 ? "at its first end" : k === 12 ? "at its second end" : `${Math.round(share * 100)} % along its way`;
    says.push(into === "the bench" ? `it goes below the bench ${where}. The bench is z = 0, and "at" is a shape's middle, so raise it by half its height.` : `it stands inside ${into} ${where}. ${thing.ready === null ? "Move it, or change where it goes." : "Give the sensor more room in the layout, or a smaller range."}`);
    break;
  }
  if (held) return says;
  const px = PHONE / wide;
  const [a, b] = [0, 1].map((share) => {
    const box = new Box3();
    for (const { min, max } of solidsAt(thing, share).map(boundsOf)) box.union(new Box3(min, max));
    return box;
  }) as [Box3, Box3];
  const [large = 0, second = 0] = a.getSize(new Vector3()).toArray().sort((x, y) => y - x);
  if (Math.min(large, 2 * second) * px < FIND_PX) says.push(`it can't be grabbed: what moves is ${formatValue(Math.round(large * 10) / 10)} mm large, which is ${Math.round(large * px)} px on a phone. Make it at least ${Math.ceil((FIND_PX * 1.4) / px)} mm, or give it "handle": "slider".`);
  // A turn shows at what is farthest from its axis.
  const goes = Math.max(...thing.moving.flatMap(({ at, size }) => [-1, 1].flatMap((x) => [-1, 1].flatMap((y) => [-1, 1].map((z) => {
    const corner = new Vector3((x * size[0]) / 2, (y * size[1]) / 2, (z * size[2]) / 2).applyMatrix4(at);
    return corner.clone().applyMatrix4(thing.pose(0)).distanceTo(corner.applyMatrix4(thing.pose(1)));
  })))));
  if (goes * px < MOVE_PX && !thing.snaps) says.push(`it goes ${Math.round(goes)} mm from end to end, too little for a finger. Let it go ${Math.ceil(MOVE_PX / px)} mm or more, or give it "handle": "slider".`);
  const eye = toEye();
  const walls = all.flatMap((each) => each.still.flatMap((shape, k) => (shape.color === "glass" || shape.kind === "text" ? [] : [stillSolids(each)[k] as Solid])));
  if (thing.handle !== "ball") for (const [share, end] of [[0, "first"], [1, "second"]] as const) {
    const points = solidsAt(thing, share).flatMap(({ middle, axes, half }) => [-0.9, 0, 0.9].flatMap((x) => [-0.9, 0, 0.9].flatMap((y) => [-0.9, 0.9].map((z) => middle.clone().addScaledVector(axes[0], x * half[0]).addScaledVector(axes[1], y * half[1]).addScaledVector(axes[2], z * half[2])))));
    const seen = points.filter((point) => !walls.some((solid) => blocks(solid, point, eye))).length / points.length;
    if (seen >= 0.1) continue;
    says.push(`it can't be grabbed at its ${end} end: the still shapes hide it. Leave a part of it outside, make what is in front "glass", or give it "handle": "slider".`);
    break;
  }
  return says;
}

/** Reads `text`, the file beside the scene, for the scene `scene`. */
export function readThings(text: string, scene: SceneMessage, senses: Senses, bench = new Bench(scene, senses)): Things {
  const problems: Problem[] = [];
  const fail = (thing: string | null, says: string, fatal = true) => void problems.push({ thing, says, fatal });
  let file: Fields;
  try {
    file = only(readJsonc(text), "things.jsonc", ["format", "things"]);
    if (file.format !== 1) wrong(`"format" is ${JSON.stringify(file.format) ?? "missing"}, and it has to be 1.`);
    if (!isFields(file.things)) wrong(`"things" has to be an object with a name for each thing, such as "things": { "hand": { … } }.`);
  } catch (error) {
    fail(null, error instanceof Error ? error.message : String(error));
    return { things: [], problems };
  }
  const things: Thing[] = [];
  for (const [name, value] of Object.entries(file.things as Fields)) {
    try {
      if (!isFields(value)) wrong("it has to be an object.");
      things.push("ready" in (value as Fields) ? readyOf(name, value as Fields, bench) : ownOf(name, value as Fields, bench));
    } catch (error) {
      if (!(error instanceof Wrong)) throw error;
      fail(name, error.message);
    }
  }
  // Sliders stand in a row in front of everything.
  const all = bench.all.clone();
  for (const thing of things) for (const solid of [...stillSolids(thing), ...solidsAt(thing, 0), ...solidsAt(thing, 0.5), ...solidsAt(thing, 1)]) all.union(new Box3(boundsOf(solid).min, boundsOf(solid).max));
  const sliders = things.filter(({ handle }) => handle === "slider");
  const placedThings = things.map((thing) => {
    const k = sliders.indexOf(thing);
    return k < 0 ? thing : { ...thing, rail: new Vector3((bench.all.min.x + bench.all.max.x) / 2 - RAIL_MM / 2, all.min.y - 14 - 20 * k, 0) };
  });
  const wide = Math.max(all.max.x - all.min.x, (all.max.y - all.min.y) * 0.8);
  for (const thing of placedThings) for (const says of checked(thing, placedThings, bench, wide)) fail(thing.name, says, false);
  return { things: placedThings, problems };
}

/** The value of `input` as a person reads it. */
export function inputText({ yes, unit }: Pick<Input, "yes" | "unit">, value: number): string {
  if (yes) return value >= 0.5 ? "on" : "off";
  if (unit === "m") return value >= 1 ? `${formatValue(value)} m` : `${formatValue(value * 100)} cm`;
  if (unit === "Pa") return `${Math.round(value / 100)} hPa`;
  return `${formatValue(value)}${unit === "" ? "" : ` ${{ degC: "°C", "%RH": "%" }[unit] ?? unit}`}`;
}
