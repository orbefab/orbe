// The build guide as the viewer gets it: the steps an agent wrote, joined with the holes, colours
// and names orbe knows. The viewer adds nothing to the words and works out only where things are.

import { Vector3 } from "three";
import type { Ref, SceneMessage, Vec3 } from "../protocol";
import { instanceAt } from "../refs";
import type { Box } from "../camera-frame";

/** One end of a wire, in the words the text and the label share. */
export interface GuideEnd {
  /** The part it plugs into, by its plain name, such as `screen`. Absent for a breadboard hole. */
  readonly on?: string;
  /** The hole, the pin or the lead's colour, such as `a9`, `SCL` or `back + rail`. */
  readonly say: string;
}

export interface GuideWire {
  /** The scene's names for its two ends, as `built.wires` has them. */
  readonly between: readonly [string, string];
  readonly colour: string;
  /** Its colour in a word, such as `Blue`. */
  readonly called: string;
  readonly ends: readonly [GuideEnd, GuideEnd];
}

/** The program a step puts on a board. */
export interface GuideProgram {
  readonly file: string;
  readonly source: string;
  readonly board: string;
  readonly library?: string;
  /** What to pick when the upload fails. */
  readonly older?: string;
}

export interface GuideStep {
  readonly title: string;
  readonly text?: string;
  /** What to check. */
  readonly look?: string;
  /** The parts this step adds, by name, in the order a hand adds them. */
  readonly parts: readonly string[];
  readonly wires: readonly GuideWire[];
  readonly program?: GuideProgram;
  /** Nodes of a part that this step fills, such as a holder's cells. They stay away until then. */
  readonly fills?: readonly { readonly part: string; readonly nodes: readonly string[] }[];
  /** Where the camera stands, in degrees, when the viewer's own choice shows it badly. */
  readonly turn?: number;
  readonly up?: number;
  /** How close the camera comes to what the step adds, from 0, everything so far, to 1. */
  readonly close?: number;
}

export interface GuideNeed {
  readonly count: number;
  readonly name: string;
  readonly note?: string;
  readonly shop?: { readonly seller: string; readonly url: string };
  readonly colours?: readonly string[];
}

export interface Guide {
  readonly title: string;
  readonly text: string;
  readonly needs: readonly GuideNeed[];
  /** The parts that go into a socket of another, such as a USB cable in `nano.usb`. */
  readonly plugs: Readonly<Record<string, string>>;
  readonly steps: readonly GuideStep[];
  /** What to do and see once it runs. */
  readonly end: { readonly title: string; readonly text?: string; readonly look?: string };
}

/** A hole or a pin a step names, in the viewer's world. */
export interface Mark {
  readonly id: string;
  readonly say: string;
  readonly at: Vector3;
  /** The way a lead goes in there. */
  readonly way: Vector3;
  /** The part, or the wire's place in `built.wires`. */
  readonly piece: string;
  /** Which end of a wire. */
  readonly end?: 0 | 1;
  /** On a part that lies loose, not on the board. */
  readonly loose: boolean;
}

export const wireName = (index: number) => `wire ${index}`;

/** Where a guide's wire is in `built.wires`, or -1 when the scene has no such wire. */
export function wireAt(scene: SceneMessage, wire: GuideWire): number {
  const [a, b] = wire.between;
  return scene.built.wires.findIndex(({ between }) => (between[0] === a && between[1] === b) || (between[0] === b && between[1] === a));
}

/** A point of the part frame, mm and +Z up, in the viewer's world. */
const world = ([x, y, z]: Vec3) => new Vector3(x, z, -y);

/** Each hole `part`'s legs go into, with its place and the way in. */
function holesOf(scene: SceneMessage, part: string): { hole: string; at: Vector3; way: Vector3 }[] {
  const found = new Map<string, { hole: string; at: Vector3; way: Vector3 }>();
  for (const { ends, kind } of scene.wires) {
    if (kind !== "contact") continue;
    for (const [from, to] of [ends, [ends[1], ends[0]]] as const) {
      if (!from.startsWith(`${part}.`)) continue;
      const [board = "", hole = ""] = to.split(".");
      const placed = instanceAt(scene, [board]);
      const group = scene.built.instances.find((each) => each.path === board);
      const anchor = placed?.part.anchors.find((each) => placed.part.leads[hole]?.includes(each.lead) === true);
      if (group === undefined || anchor === undefined || placed?.part.strips === undefined) continue;
      const m = group.matrix;
      const turn = (v: Vec3, move: number): Vec3 => [0, 1, 2].map((k) => (m[k] ?? 0) * v[0] + (m[4 + k] ?? 0) * v[1] + (m[8 + k] ?? 0) * v[2] + move * (m[12 + k] ?? 0)) as unknown as Vec3;
      found.set(to, { hole, at: world(turn(anchor.at, 1)), way: world(turn(anchor.axis, 0)) });
    }
  }
  return [...found.values()];
}

/** The ends of each row of holes, since a board's thirty names would hide the board. */
function rowEnds<T extends { hole: string }>(holes: readonly T[]): T[] {
  if (holes.length <= 6) return [...holes];
  const column = ({ hole }: T) => Number(hole.slice(1));
  return [...new Set(holes.map(({ hole }) => hole[0]))].flatMap((row) => {
    const own = holes.filter(({ hole }) => hole[0] === row).sort((a, b) => column(a) - column(b));
    return [own[0] as T, own.at(-1) as T];
  });
}

/** What a step names in the picture. */
export function marksOf(scene: SceneMessage, step: GuideStep): Mark[] {
  const marks: Mark[] = [];
  for (const part of step.parts) {
    for (const { hole, at, way } of rowEnds(holesOf(scene, part))) marks.push({ id: `${part}.${hole}`, say: hole, at, way, piece: part, loose: false });
  }
  for (const wire of step.wires) {
    const index = wireAt(scene, wire);
    const built = scene.built.wires[index];
    if (built === undefined) continue;
    built.ends.forEach(({ at, axis }, end) => {
      const own = built.between[end] === wire.between[0] ? wire.ends[0] : wire.ends[1];
      marks.push({ id: `${index}.${end}`, say: own.say, at: new Vector3(...at), way: new Vector3(...axis).negate(), piece: wireName(index), end: end as 0 | 1, loose: Math.abs(axis[1]) < 0.5 });
    });
  }
  return marks;
}

/** Whether the guide builds this scene: every name it uses is there, and it leaves out no wire and no
 * part but the boards things go into. An agent that changes the circuit leaves a guide behind that is
 * no longer true, and a wrong step is worse than none. */
export function guideFits(scene: SceneMessage, guide: Guide): boolean {
  const has = (part: string) => scene.built.instances.some(({ path }) => path === part);
  if (!guide.steps.every(({ parts, wires }) => parts.every(has) && wires.every((wire) => wireAt(scene, wire) >= 0))) return false;
  const added = new Set(guide.steps.flatMap(({ parts }) => parts));
  const wired = new Set(guide.steps.flatMap(({ wires }) => wires.map((wire) => wireAt(scene, wire))));
  const board = (part: string) => instanceAt(scene, [part])?.part.strips !== undefined;
  return wired.size === scene.built.wires.length && scene.built.instances.every(({ path }) => path.includes(".") || added.has(path) || board(path));
}

/** What a step's picture shows. */
export interface Aim {
  readonly box: Box;
  /** Degrees about the vertical, 0 from the front, and degrees above the table. */
  readonly turn: number;
  readonly up: number;
}

/** What a step puts on the build: its parts by name, its wires by their two ends, and its program. */
const addsOf = ({ parts, wires, program }: GuideStep): string[] => [...parts, ...wires.map(({ between }) => [...between].sort().join(" ")), ...(program === undefined ? [] : [program.source])];

/** What stands on a person's desk who is at `step` of `guide`: all that the steps before it add. */
export function builtBefore(guide: Guide, step: number): ReadonlySet<string> {
  return new Set(guide.steps.slice(0, Math.max(0, step - 1)).flatMap(addsOf));
}

/** The person built all that this step adds, from the steps for the circuit before. */
export function builtAlready(step: GuideStep, has: ReadonlySet<string>): boolean {
  const adds = addsOf(step);
  return adds.length > 0 && adds.every((name) => has.has(name));
}

/** Where a person who has `has` on the desk goes on in `guide`: the first step that adds something. */
export function goOnAt(guide: Guide, has: ReadonlySet<string>): number {
  const at = guide.steps.findIndex((step) => !builtAlready(step, has));
  return at < 0 ? guide.steps.length : at + 1;
}

/** What stands on the desk and has no place in the `next` steps, in words, to take out first. */
export function leftOver(guide: Guide, next: Guide, has: ReadonlySet<string>): string[] {
  const stays = new Set(next.steps.flatMap(addsOf));
  return guide.steps.flatMap(({ parts, wires }) => [
    ...parts.filter((name) => has.has(name) && !stays.has(name)).map((name) => `the part ${name}`),
    ...wires.flatMap(({ between, called, ends }) => {
      const name = [...between].sort().join(" ");
      const end = ({ on, say }: GuideEnd) => (on === undefined ? say : `${on} ${say}`);
      return has.has(name) && !stays.has(name) ? [`the ${called.toLowerCase()} wire from ${end(ends[0])} to ${end(ends[1])}`] : [];
    }),
  ]);
}

/** Where a person was, by the guide's title, so a reload or a pause for lunch goes on there. One
 * more than the last step is a build that is done. */
const keptAt = (guide: Guide) => `orbe-guide:${guide.title}`;
export function keptStep(guide: Guide): number {
  try {
    const kept = Number(window.localStorage.getItem(keptAt(guide)));
    return Number.isInteger(kept) && kept > 0 && kept <= guide.steps.length + 1 ? kept : 0;
  } catch {
    return 0;
  }
}
export function keepStep(guide: Guide, step: number): void {
  try {
    window.localStorage.setItem(keptAt(guide), String(step));
  } catch {
    // A page that keeps nothing starts at the first step.
  }
}
