// What a part senses in the room: where it looks from, which way, and which input that is. It is
// data a part file could carry, so the viewer knows no part by its name.

import { Matrix4, Vector3 } from "three";
import { readJsonc } from "./jsonc";
import type { BuiltInstance, SceneMessage, Vec3, WorldName } from "./protocol";

export interface Sense {
  readonly what: string;
  /** The part's own live param. */
  readonly sets?: string;
  /** The quantity of the scene it reads. */
  readonly world?: WorldName;
  /** It feels how the build is held. */
  readonly by?: "leaning";
  /** Where it senses from and which way it looks, in its part's frame, in mm. */
  readonly eye: Vec3;
  readonly looks: Vec3;
  /** How near and how far it senses, in the unit of the input. */
  readonly reach?: readonly [number, number];
  /** It answers what moves. */
  readonly reads?: "movement";
}
export type Senses = Readonly<Record<string, { readonly senses: readonly Sense[] }>>;

export const sensesOf = (text: string): Senses => (readJsonc(text) as { parts: Senses }).parts;

let current: Senses = {};
export const setSenses = (next: Senses): void => void (current = next);
export const sensesNow = (): Senses => current;

/** One sensor of the scene, in the scene's own frame: mm, z up. */
export interface Sensor {
  /** Its part's path without `@`, such as `us` or `air.u`. */
  readonly path: string;
  readonly sense: Sense;
  /** What `orbe set` calls its input, such as `@us.distance` or `light`. */
  readonly input: string;
  readonly eye: Vector3;
  readonly looks: Vector3;
}

/** Where each instance of the scene stands, in the scene's frame. */
export function framesOf(scene: SceneMessage): ReadonlyMap<string, Matrix4> {
  const all: Matrix4[] = [];
  return new Map(
    scene.built.instances.map((instance: BuiltInstance) => {
      const own = new Matrix4().fromArray(instance.matrix as number[]);
      const under = instance.on === undefined ? undefined : all[instance.on.instance];
      const frame = under === undefined ? own : under.clone().multiply(own);
      all.push(frame);
      return [instance.path, frame];
    }),
  );
}

export function sensorsOf(scene: SceneMessage, senses: Senses = current): readonly Sensor[] {
  const frames = framesOf(scene);
  return scene.built.instances.flatMap(({ path, part }) =>
    (senses[part]?.senses ?? []).map((sense) => {
      const frame = frames.get(path) as Matrix4;
      return {
        path,
        sense,
        input: sense.world ?? `@${path}.${sense.sets ?? sense.what}`,
        eye: new Vector3(...sense.eye).applyMatrix4(frame),
        looks: new Vector3(...sense.looks).transformDirection(frame).normalize(),
      };
    }),
  );
}
