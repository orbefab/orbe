// How a build leans, for a chip on it that feels gravity and turns. A page has one lean for the whole
// build, and this file works out what each axis of each chip reads there and sends that as `set`s.
// Everything is in the scene's own frame: +X right, +Y to the back, +Z up.

import { Matrix4, Quaternion, Vector3 } from "three";
import { stepped } from "./dial";
import type { Command, FrameMessage, LiveParam, SceneMessage } from "./protocol";

/** Degrees from how the scene starts: `side` with the right side down, `front` with the near side down. */
export interface Lean {
  readonly side: number;
  readonly front: number;
}

export const FLAT: Lean = { side: 0, front: 0 };
/** The build goes no farther than on edge, whichever way that is. */
export const MOST = 90;
const DEG = Math.PI / 180;

export function leanTurn({ side, front }: Lean): Quaternion {
  const angle = Math.hypot(side, front);
  return new Quaternion().setFromAxisAngle(new Vector3(front, side, 0).divideScalar(angle || 1), angle * DEG);
}

/** `side` and `front` held to {@link MOST} together. */
export function leanTo(side: number, front: number): Lean {
  const over = Math.max(1, Math.hypot(side, front) / MOST);
  return { side: side / over, front: front / over };
}

/** The turn rate a gyroscope reads, in degrees a second on its own axes. A rate holds until the next
 * `set`, so each one makes up for how long the last one ran, and all of them add up to the turn the
 * build made. */
export class Gyro {
  private rate = new Vector3();
  private every = 40;

  constructor(
    private at: Quaternion,
    private t: number,
  ) {}

  /** The rate to set at `t` ms of simulated time with the chip turned to `now`. */
  next(now: Quaternion, t: number): readonly number[] {
    const gone = t - this.t;
    this.t = t;
    // Paused, a hand moves the build in no time at all.
    if (gone <= 0) return this.rest(now);
    const speed = this.rate.length();
    if (speed > 0) this.at.multiply(new Quaternion().setFromAxisAngle(this.rate.clone().divideScalar(speed), speed * DEG * (gone / 1000)));
    this.every += (Math.min(150, Math.max(16, gone)) - this.every) * 0.3;
    const left = this.at.clone().invert().multiply(now);
    if (left.w < 0) left.set(-left.x, -left.y, -left.z, -left.w);
    const half = Math.hypot(left.x, left.y, left.z);
    const turn = (2 * Math.atan2(half, left.w)) / DEG;
    if (turn < 0.5) return this.rest(now);
    this.rate.set(left.x, left.y, left.z).multiplyScalar(Math.min(turn / (this.every / 1000), 2000) / half).round();
    return this.rate.toArray();
  }

  private rest(now: Quaternion): readonly number[] {
    this.at.copy(now);
    this.rate.set(0, 0, 0);
    return [0, 0, 0];
  }
}

interface Axis {
  readonly param: LiveParam;
  readonly channel: number;
}
interface Chip {
  /** How it sits on the build. */
  readonly turn: Quaternion;
  readonly accel: readonly Axis[];
  readonly gyro: readonly Axis[];
}

/** How the part at `path` is turned in the scene. */
function turnOf({ built: { instances } }: SceneMessage, path: string): Quaternion {
  const world = new Matrix4();
  for (let at = instances.find((each) => each.path === path); at !== undefined; at = at.on && instances[at.on.instance]) {
    world.premultiply(new Matrix4().fromArray(at.matrix as number[]));
  }
  return new Quaternion().setFromRotationMatrix(world);
}

/** Every chip of `scene` that feels gravity on its x, y and z, with the turn rates of the same part. */
function chipsOf(scene: SceneMessage): readonly Chip[] {
  const parts = new Map<string, Axis[]>();
  for (const [channel, param] of (scene.params ?? []).entries()) {
    const path = param.ref.slice(1, param.ref.lastIndexOf("."));
    parts.set(path, [...(parts.get(path) ?? []), { param, channel }]);
  }
  return [...parts].flatMap(([path, axes]) => {
    const three = (unit: string) => ["x", "y", "z"].flatMap((axis) => axes.find(({ param }) => param.unit === unit && param.ref.endsWith(axis)) ?? []);
    const [accel, gyro] = [three("g"), three("deg/s")];
    return accel.length < 3 ? [] : [{ turn: turnOf(scene, path), accel, gyro: gyro.length < 3 ? [] : gyro }];
  });
}

export class Tilt {
  private at = new Quaternion();
  private gyros: readonly Gyro[] = [];
  private turning = false;

  private constructor(private readonly chips: readonly Chip[]) {}

  /** The lean of `scene`, or null when no chip on it feels one. */
  static of(scene: SceneMessage): Tilt | null {
    const chips = chipsOf(scene);
    return chips.length === 0 ? null : new Tilt(chips);
  }

  /** Whether `param` is one the lean works out. */
  has(param: LiveParam): boolean {
    return this.chips.some(({ accel, gyro }) => [...accel, ...gyro].some((axis) => axis.param === param));
  }

  /** The lean that a frame's `params` show. */
  lean(params: FrameMessage["params"]): Lean {
    const { turn, accel } = this.chips[0] as Chip;
    const felt = accel.map(({ param, channel }) => params?.[channel] ?? param.start);
    if (accel.every(({ param }, k) => felt[k] === param.start)) return FLAT;
    const up = new Vector3(...(felt as [number, number, number])).applyQuaternion(turn);
    const flat = Math.hypot(up.x, up.y);
    const angle = Math.atan2(flat, up.z) / DEG / (flat || 1);
    return leanTo(-up.x * angle, up.y * angle);
  }

  /** Turns the build some of the way to `to` and sends what its chips feel there. True while there is
   * more to go. */
  async step(to: Lean, { state, t_ps, params }: FrameMessage, send: (command: Command) => Promise<unknown>): Promise<boolean> {
    const t = t_ps / 1e9;
    if (!this.turning) {
      this.at = leanTurn(this.lean(params));
      this.gyros = this.chips.map(({ turn }) => new Gyro(this.at.clone().multiply(turn), t));
    }
    const want = leanTurn(to);
    const there = state !== "playing" || this.at.angleTo(want) < DEG;
    if (there) this.at.copy(want);
    else this.at.slerp(want, 0.4);
    const sets: Command[] = [];
    let still = there;
    for (const [k, { turn, accel, gyro }] of this.chips.entries()) {
      const now = this.at.clone().multiply(turn);
      const rates = (this.gyros[k] as Gyro).next(now, t);
      const up = new Vector3(0, 0, 1).applyQuaternion(now.invert()).toArray();
      // Back at 0 each axis reads what the scene starts it at.
      const home = there && to.side === 0 && to.front === 0;
      for (const [axis, { param }] of accel.entries()) sets.push({ cmd: "set", ref: param.ref, value: home ? param.start : stepped(param, up[axis] as number) });
      for (const [axis, { param }] of gyro.entries()) {
        const value = stepped(param, rates[axis] as number);
        // A page that goes away in the middle of a turn leaves no chip turning.
        sets.push({ cmd: "set", ref: param.ref, value, ...(value === 0 ? {} : { rest: 0 }) });
        if (value !== 0) still = false;
      }
    }
    this.turning = !still;
    await Promise.all(sets.map(send));
    return !still;
  }
}
