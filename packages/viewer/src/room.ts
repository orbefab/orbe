// What a hand does with the build in the room around it. The build can be taken off the bench and
// leaned, and a tilt sensor on it feels the bench's down and how it turns. A wooden hand goes along the
// line straight out of a distance sensor, and the light over the bench goes up and down. This file
// holds where they are and what each sensor feels there, and sends that as `set`s. In a real version
// the session would work it out.
//
// The bench is the viewer's world: mm, +Y up.

import { Box3, type BufferGeometry, Group, Matrix4, Mesh, type Object3D, Quaternion, Raycaster, Vector3 } from "three";
import { type DrawnScene, tagOf } from "./draw";
import { handProp, SPAN } from "./props";
import type { Command, FrameMessage, LiveParam, Ref, Reply, SceneMessage, Vec3 } from "./protocol";
import { sensesNow } from "./senses";
import { ThingSet } from "./thing-set";

const UP = new Vector3(0, 1, 0);
const DEG = Math.PI / 180;

/** How the build is held, in degrees: which side is down. `side` is positive with the right side
 * down, and `front` with the near side down. */
export interface Lean {
  readonly side: number;
  readonly front: number;
}

export const FLAT: Lean = { side: 0, front: 0 };
export const leanAngle = ({ side, front }: Lean) => Math.hypot(side, front);

/** The turn that `lean` gives the build. */
export function leanTurn({ side, front }: Lean, into = new Quaternion()): Quaternion {
  const angle = Math.hypot(side, front);
  if (angle < 1e-6) return into.identity();
  const axis = new Vector3().crossVectors(UP, new Vector3(side / angle, 0, front / angle));
  return into.setFromAxisAngle(axis, angle * DEG);
}

/** How near flat, on edge or along one side a drag must come to settle there, in degrees. */
const CATCH = 3;
export const MOST = 90;

/** The lean a drag asks for, held to a quarter turn, and caught at flat, on edge and straight to a
 * side, where a hand would feel it line up. */
export function caught(side: number, front: number): Lean {
  const angle = Math.hypot(side, front);
  if (angle < CATCH) return FLAT;
  let to = Math.min(angle, MOST);
  if (MOST - to < CATCH) to = MOST;
  let towards = Math.atan2(front, side);
  const square = Math.round(towards / (Math.PI / 2)) * (Math.PI / 2);
  if (Math.abs(towards - square) * to < CATCH) towards = square;
  const tidy = (value: number) => Math.round(value * 10) / 10 + 0;
  return { side: tidy(to * Math.cos(towards)), front: tidy(to * Math.sin(towards)) };
}

/** What an accelerometer at rest reads, in g, on the axes of the part whose world matrix this is:
 * the bench pushes it up, so the axis that points up reads 1. */
export function feltGravity(world: Matrix4): Vec3 {
  const axis = new Vector3();
  const along = (column: number) => axis.setFromMatrixColumn(world, column).normalize().y;
  return [along(0), along(1), along(2)];
}

/** The turn rate a gyroscope reads, in degrees a second on its own axes. It follows the drawn turn
 * by what the sketch could have added up so far: each rate holds until the next `set`, so the rates
 * times how long the circuit ran with them always come to the turn the build made. */
export class Gyro {
  private at: Quaternion | null = null;
  private rate = new Vector3();
  private t = 0;
  private every = 40;

  /** The rate to set at `t` ms of simulated time with the part turned to `now`. */
  next(now: Quaternion, t: number): Vec3 {
    const gone = t - this.t;
    this.t = t;
    // Paused, a hand moves the build in no time at all.
    if (this.at === null || gone <= 0) {
      this.at = now.clone();
      this.rate.set(0, 0, 0);
      return [0, 0, 0];
    }
    const angle = this.rate.length() * DEG * (gone / 1000);
    if (angle > 0) this.at.multiply(new Quaternion().setFromAxisAngle(this.rate.clone().normalize(), angle));
    this.every += (Math.min(150, Math.max(16, gone)) - this.every) * 0.3;
    const left = this.at.clone().invert().multiply(now);
    if (left.w < 0) left.set(-left.x, -left.y, -left.z, -left.w);
    const half = Math.hypot(left.x, left.y, left.z);
    const turn = 2 * Math.atan2(half, left.w);
    if (turn < 0.05 * DEG) {
      this.at.copy(now);
      this.rate.set(0, 0, 0);
      return [0, 0, 0];
    }
    const by = Math.min(turn / DEG / (this.every / 1000), 2000) / half;
    this.rate.set(left.x * by, left.y * by, left.z * by);
    const [x, y, z] = this.rate.toArray().map((value) => Math.round(value)) as [number, number, number];
    this.rate.set(x, y, z);
    return [x + 0, y + 0, z + 0];
  }
}

/** Where a distance sensor's face lies and which way it looks, in its part frame, and how far in mm. */
interface Eye {
  readonly face: Vec3;
  readonly looks: Vec3;
  readonly most: number;
}
/** Where the part `id` measures a distance from, when it does. */
const eyeOf = (id: string): Eye | undefined => {
  const sense = sensesNow()[id]?.senses.find(({ what }) => what === "distance");
  return sense === undefined ? undefined : { face: sense.eye, looks: sense.looks, most: 1000 * (sense.reach?.[1] ?? 4) };
};

/** The first 4 cm of a sensor's line are as long as they say. From there each doubling is one more
 * step of 28 mm, so 4 m still fits a bench. */
const TRUE_MM = 40;
export const drawnAt = (mm: number): number => (mm <= TRUE_MM ? mm : TRUE_MM * (1 + Math.log(mm / TRUE_MM)));
const readAt = (along: number): number => (along <= TRUE_MM ? along : TRUE_MM * Math.exp(along / TRUE_MM - 1));
/** The marks along the line, in cm. */
export const MARKS_CM = [2, 5, 10, 20, 50, 100, 200, 400] as const;
/** The closest a thing comes to a sensor's face, in mm. */
const NEAREST = 20;
/** How high a hand lifts the build off the bench. */
const LIFT_MM = 16;

const SEND_MS = 33;

/** A cable's soft end: where each of its points lies on the build, and the middle of the cable there. */
class Tail {
  private geometry: BufferGeometry | null = null;
  private rest = new Float32Array();
  private middles: Vector3[] = [];

  constructor(private readonly mesh: Mesh) {}

  /** Lays what would go through the bench on top of it, as a real cable bends where it lands. */
  lay(floor: number): void {
    const { mesh } = this;
    // The scene may dress the mesh in another geometry.
    if (mesh.geometry !== this.geometry) {
      this.geometry = mesh.geometry.clone();
      mesh.geometry = this.geometry;
      this.rest = (this.geometry.getAttribute("position").array as Float32Array).slice();
      const slices = new Map<number, { sum: Vector3; count: number }>();
      const point = new Vector3();
      const at: number[] = [];
      this.geometry.computeBoundingBox();
      const { min, max } = this.geometry.boundingBox as Box3;
      for (let k = 0; k < this.rest.length; k += 3) {
        point.fromArray(this.rest, k);
        const slice = Math.round(((point.x - min.x) / (max.x - min.x)) * 20);
        const found = slices.get(slice) ?? { sum: new Vector3(), count: 0 };
        found.sum.add(point);
        found.count += 1;
        slices.set(slice, found);
        at.push(slice);
      }
      const means = new Map([...slices].map(([slice, { sum, count }]) => [slice, sum.divideScalar(count)]));
      this.middles = at.map((slice) => means.get(slice) as Vector3);
    }
    const position = (this.geometry as BufferGeometry).getAttribute("position");
    mesh.updateWorldMatrix(true, false);
    const world = mesh.matrixWorld;
    const back = world.clone().invert();
    const [middle, point] = [new Vector3(), new Vector3()];
    for (let k = 0; k < this.middles.length; k += 1) {
      point.fromArray(this.rest, 3 * k);
      const under = floor + CABLE_MM - middle.copy(this.middles[k] as Vector3).applyMatrix4(world).y;
      if (under > 0) {
        point.applyMatrix4(world);
        point.y += under;
        point.applyMatrix4(back);
      }
      position.setXYZ(k, point.x, point.y, point.z);
    }
    position.needsUpdate = true;
  }
}
/** Half the thickness of a USB cable. */
const CABLE_MM = 2;

/** A sensor that measures how far away something is, and the hand in front of it.
 * All of it is on the build as it lies flat, and goes with the build. */
export interface Reach {
  readonly ref: Ref;
  readonly param: LiveParam;
  readonly channel: number;
  /** The sensor's face, and the way it looks. */
  readonly from: Vector3;
  readonly along: Vector3;
  /** Where the hand waits, beside the line. */
  readonly rest: Vector3;
  /** From here to there in mm the hand goes, and past the end nothing is there. */
  readonly near: number;
  readonly far: number;
  /** How long the line is drawn, in mm. It ends early at the table or at the build's own parts. */
  readonly end: number;
  readonly prop: Group;
}

/** The light over the bench, on an arc from night to full sun. */
export interface Arc {
  readonly channel: number;
  readonly middle: Vector3;
  readonly wide: number;
  readonly high: number;
  /** Lux at both ends. */
  readonly from: number;
  readonly to: number;
}

/** A tilt sensor on the build, and where it is while the build lies flat. */
export interface Tilt {
  readonly ref: Ref;
  readonly at: Matrix4;
  readonly gyro: Gyro;
}
type Setting = Extract<Command, { cmd: "set" }>;

/** What {@link Room} tells the page, a new value whenever it changes. */
export interface RoomState {
  readonly lean: Lean;
  /** A hand has the build. */
  readonly inHand: boolean;
  /** How far away the hand in front of each sensor is, in mm, or null for nothing there. */
  readonly far: Readonly<Record<Ref, number | null>>;
  /** The light on the bench, in lux, or null when the scene has none. */
  readonly light: number | null;
  /** The sensor whose hand moves, or the sun. */
  readonly held: Ref | typeof LIGHT | null;
}

export const LIGHT = "@world-light" as Ref;
/** The build itself, which one name leans however many sensors feel it. */
export const LEAN = "@lean of the build" as Ref;
const REST: RoomState = { lean: FLAT, inHand: false, far: {}, light: null, held: null };

/** The light at `share` of the sun's arc, 0 to 1. The same step along it is always the same number
 * of times the light, and a whole bench starts at night. */
export const luxAt = ({ from, to }: Arc, share: number): number => (share < 0.012 && from <= 1 ? 0 : Number((Math.max(from, 1) * (to / Math.max(from, 1)) ** share).toPrecision(2)));
export const shareOf = ({ from, to }: Arc, lux: number): number => Math.max(0, Math.min(1, Math.log(Math.max(lux, 1) / Math.max(from, 1)) / Math.log(to / Math.max(from, 1))));
const HALF_ARC = (2 / 3) * Math.PI;
/** Where the sun stands at `share`: it rises on the left and is highest a little right of the middle. */
export const sunAt = ({ middle, wide, high }: Arc, share: number, into = new Vector3()): Vector3 =>
  into.set(middle.x - wide * Math.cos(share * HALF_ARC), middle.y + high * Math.sin(share * HALF_ARC), middle.z);

export class Room {
  /** Holds everything drawn of the build, posed as the hand has it. */
  readonly build = new Group();
  /** The tilt sensors, the distance sensors and the light, when the scene has them. */
  tilts: readonly Tilt[] = [];
  reaches: readonly Reach[] = [];
  arc: Arc | null = null;
  /** What the project's own things.jsonc puts around the build, in place of the hands and the sun. */
  things: ThingSet | null = null;
  private lit = -1;
  /** While the steps show, only the build is there. */
  away = false;

  private state: RoomState = REST;
  private readonly listeners = new Set<() => void>();
  private pivot = new Vector3();
  private corners: Vector3[] = [];
  private lift = 0;
  private tails: Tail[] = [];
  private sent = new Map<string, number>();
  private busy = false;
  private sentAt = 0;
  private felt = false;
  private starts = new Map<string, number>();
  /** What a hand has set, with the value the scene started it at, and what a changed scene must hear
   * again. */
  private readonly set = new Map<string, { readonly command: Setting; readonly start: number }>();
  private again = new Map<string, Command>();

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  get = (): RoomState => this.state;
  private put(next: Partial<RoomState>): void {
    this.state = { ...this.state, ...next };
    for (const listener of this.listeners) listener();
  }

  clear(away: boolean): void {
    this.away = away;
    this.put({});
  }

  /** Takes a scene just built, flat on its bench. What a hand did to the one before stays, where the
   * new one has the same thing. */
  open(scene: SceneMessage & { readonly things?: string }, built: DrawnScene): void {
    this.things?.root.removeFromParent();
    this.things = scene.things === undefined ? null : new ThingSet(scene.things, scene);
    const own = this.things !== null;
    const { lean, inHand } = this.state;
    const leaned = this.tilts.length > 0;
    this.build.position.set(0, 0, 0);
    this.build.quaternion.identity();
    this.build.updateMatrixWorld();
    this.lift = 0;
    this.sent.clear();
    this.felt = false;
    this.startWith(scene);
    const params = scene.params ?? [];
    const all = new Box3();
    for (const { min, max } of built.boxes) all.union(new Box3(new Vector3(...min), new Vector3(...max)));
    // A cable's soft end bends on the bench, so it does not hold the build up.
    this.tails = [];
    const wires = built.boxes.slice(built.boxes.length - built.wires.length);
    const stiff: { min: Vec3; max: Vec3 }[] = [...wires];
    for (const { name, part } of scene.instances) {
      const whole = objectOf(built, `@${name}`);
      if (whole === null) continue;
      whole.traverse((mesh) => {
        if (!(mesh instanceof Mesh) || !mesh.visible) return;
        mesh.geometry.boundingBox ?? mesh.geometry.computeBoundingBox();
        const box = new Box3().copy(mesh.geometry.boundingBox as Box3).applyMatrix4(mesh.matrixWorld);
        const local = new Box3().copy(mesh.geometry.boundingBox as Box3).applyMatrix4(mesh.matrixWorld.clone().premultiply(whole.matrixWorld.clone().invert()));
        if (part.startsWith("usb-cable") && local.min.x < -40) this.tails.push(new Tail(mesh));
        else stiff.push({ min: box.min.toArray(), max: box.max.toArray() });
      });
    }
    this.corners = stiff.flatMap(({ min, max }) =>
      [0, 1, 2, 3, 4, 5, 6, 7].map((k) => new Vector3(k & 1 ? max[0] : min[0], k & 2 ? max[1] : min[1], k & 4 ? max[2] : min[2]))
    );
    const board = new Box3().setFromPoints(this.corners);
    this.pivot.set((board.min.x + board.max.x) / 2, all.min.y, (board.min.z + board.max.z) / 2);
    this.tilts = params.flatMap(({ ref: param }) => {
      const ref = param.endsWith(".accel_x") ? (param.slice(0, -".accel_x".length) as Ref) : null;
      return ref === null ? [] : [{ ref, at: objectOf(built, ref)?.matrixWorld.clone() ?? new Matrix4(), gyro: new Gyro() }];
    });

    const taken = stiff.map(({ min, max }) => new Box3(new Vector3(...min), new Vector3(...max)));
    const reaches: Reach[] = [];
    for (const { name, part } of scene.instances) {
      const eye = own ? undefined : eyeOf(part);
      const channel = params.findIndex((param) => param.ref === `@${name}.distance`);
      const whole = eye === undefined || channel < 0 ? null : objectOf(built, `@${name}`);
      if (eye === undefined || whole === null) continue;
      const reach = this.reachOf(built, whole, `@${name}`, params[channel] as LiveParam, channel, eye, all.min.y - 0.5, taken);
      if (reach !== null) {
        reaches.push(reach);
        const [x, y] = SPAN;
        taken.push(new Box3(reach.rest.clone().add(new Vector3(-x, -1, -y)), reach.rest.clone().add(new Vector3(x, 40, y))));
      }
    }
    this.reaches = reaches;
    const light = (scene.world ?? []).findIndex((each) => each.name === "light");
    const wide = Math.max(62, (board.max.x - board.min.x) * 0.55);
    this.lit = light;
    this.arc =
      light < 0 || own
        ? null
        : { channel: light, middle: new Vector3(this.pivot.x, all.min.y + 8, all.min.z - 16), wide, high: Math.max(all.max.y - all.min.y + 12, wide * 0.72), from: scene.world?.[light]?.min ?? 0, to: scene.world?.[light]?.max ?? 100000 };

    const far = Object.fromEntries(reaches.map((reach) => [reach.ref, this.read(reach, this.kept(reach.param.ref) ?? reach.param.start)])) as Record<Ref, number | null>;
    for (const reach of reaches) this.place(reach, far[reach.ref] ?? null, 1);
    this.put({ ...REST, ...(leaned && this.tilts.length > 0 ? { lean, inHand } : {}), far, light: light < 0 ? null : (this.kept("light") ?? scene.world?.[light]?.start ?? 0) });
  }

  /** Learns what the scene starts at, and which of what a hand had set it must hear again. */
  private startWith(scene: SceneMessage): void {
    this.starts = new Map([...(scene.params ?? []).map(({ ref, start }) => [ref, start] as const), ...(scene.world ?? []).map(({ name, start }) => [name, start] as const)]);
    this.again.clear();
    for (const [key, { command, start }] of this.set) {
      if (this.starts.get(key) !== start) this.set.delete(key);
      else this.again.set(key, command);
    }
  }
  private kept(key: string): number | undefined {
    const command = this.set.get(key)?.command;
    return command === undefined ? undefined : Number(command.value);
  }

  /** Keeps what a hand set, for the scene that comes after a change. */
  note(command: Command): void {
    if (command.cmd === "set" && "ref" in command && /\.(accel|gyro)_[xyz]$/.test(command.ref)) return;
    if (command.cmd !== "set" || typeof command.value === "string" || ("rest" in command && command.rest !== undefined)) return;
    const key = "quantity" in command ? command.quantity : command.ref;
    const start = this.starts.get(key);
    if (start === undefined) return;
    if (Number(command.value) === start) this.set.delete(key);
    else this.set.set(key, { command, start });
    this.again.delete(key);
    this.put({});
  }

  /** Something is set to other than the scene's own value. */
  changed(): boolean {
    return leanAngle(this.state.lean) > 0 || this.set.size > 0;
  }

  /** Puts everything back as the scene starts it, and returns the `set`s that tell the session. */
  reset(now: number): readonly Command[] {
    const back = [...this.set.values()].map(({ command, start }) => ({ ...command, value: typeof command.value === "boolean" ? start !== 0 : start }) as Command);
    this.set.clear();
    this.again.clear();
    this.touched.clear();
    this.sent.clear();
    // The frames on their way still show what was.
    this.sentAt = now;
    const far = Object.fromEntries(this.reaches.map((reach) => [reach.ref, this.read(reach, reach.param.start)])) as Record<Ref, number | null>;
    this.put({ lean: FLAT, far, light: this.lit < 0 ? null : (this.starts.get("light") ?? 0) });
    this.things?.reset(now);
    return back;
  }

  /** Where the hand in front of the sensor `whole` goes, or null when it looks into the table or at
   * the build's own parts from too near to put anything there. */
  private reachOf(built: DrawnScene, whole: Object3D, ref: Ref, param: LiveParam, channel: number, eye: Eye, floor: number, taken: readonly Box3[]): Reach | null {
    const from = new Vector3(...eye.face).applyMatrix4(whole.matrixWorld);
    const along = new Vector3(...eye.looks).transformDirection(whole.matrixWorld).normalize();
    const far = eye.most;
    let end = drawnAt(far);
    const table = along.y < -0.05 ? (from.y - floor) / -along.y : Number.POSITIVE_INFINITY;
    const own = new Set<Object3D>();
    whole.traverse((each) => void own.add(each));
    const ray = new Raycaster(from.clone().addScaledVector(along, 1), along);
    const part = ray.intersectObject(built.root, true).find(({ object }) => !own.has(object) && object.visible)?.distance ?? Number.POSITIVE_INFINITY;
    end = Math.min(end, table - 2, part - 2);
    if (end < NEAREST + 12) return null;
    const [x, z] = SPAN;
    // Beside the line, on the bench, and clear of what lies there already.
    const flat = new Vector3(along.x, 0, along.z);
    const base = from.clone().setY(floor).addScaledVector(flat, 40);
    const spot = new Box3();
    const at = new Vector3();
    let rest = base.clone();
    search: for (let away = 30; away < 220; away += 6) {
      for (const [dx, dz] of [[-1, 0], [0, 1], [1, 0], [-0.8, 0.8], [0.8, 0.8], [0, -1]] as const) {
        at.copy(base).add(new Vector3(dx * away, 0, dz * away));
        spot.min.set(at.x - x - 5, floor - 1, at.z - z - 5);
        spot.max.set(at.x + x + 5, floor + 60, at.z + z + 5);
        if (taken.some((box) => box.intersectsBox(spot))) continue;
        rest = at.clone();
        break search;
      }
    }
    return { ref, param, channel, from, along, rest, near: NEAREST, far, end, prop: this.propFor(ref) };
  }

  private readonly props = new Map<Ref, Group>();
  private propFor(ref: Ref): Group {
    const prop = this.props.get(ref) ?? handProp();
    this.props.set(ref, prop);
    return prop;
  }

  /** How far away the hand is when the sensor reads `value`. */
  private read(reach: Reach, value: number): number | null {
    const mm = Math.round(value * 1000);
    return mm > reach.far ? null : mm;
  }

  /** The place of the hand `mm` away, or beside the line for null. `share` is how much of the way
   * there it goes now. */
  private readonly to = { at: new Vector3(), turn: new Quaternion(), basis: new Matrix4() };
  private place(reach: Reach, mm: number | null, share: number, loose: Vector3 | null = null): boolean {
    const { at, turn, basis } = this.to;
    const { prop, from, along, rest, end } = reach;
    const standing = Math.abs(along.y) < 0.5;
    if (mm === null && loose === null) {
      at.copy(rest);
      at.y += 0.8;
      turn.identity();
    } else {
      at.copy(loose ?? at.copy(from).addScaledVector(along, Math.min(end, drawnAt(Math.max(mm ?? 0, 4)))));
      // +Y goes on away from the sensor. The fingers point away from the person, or up.
      const tip = standing ? new Vector3(0, 1, 0) : new Vector3(0, 0, -1);
      const back = tip.addScaledVector(along, -tip.dot(along)).normalize().negate();
      turn.setFromRotationMatrix(basis.makeBasis(new Vector3().crossVectors(along, back), along, back));
    }
    const off = prop.position.distanceTo(at) + 40 * prop.quaternion.angleTo(turn);
    if (off < 0.02) return false;
    if (share >= 1 || off < 0.2) {
      prop.position.copy(at);
      prop.quaternion.copy(turn);
    } else {
      prop.position.lerp(at, share);
      prop.quaternion.slerp(turn, share);
    }
    return true;
  }

  /** What a hand moves around the build, so its shadow goes along. */
  get movers(): readonly Group[] {
    return [...this.reaches.map(({ prop }) => prop), ...(this.things?.placed.map(({ moving }) => moving) ?? [])];
  }

  /** Everything drawn around the build that takes the light of the look. */
  get dressed(): readonly Group[] {
    return [...this.reaches.map(({ prop }) => prop), ...(this.things?.dressed ?? [])];
  }

  carry(held: RoomState["held"]): void {
    if (held === null) {
      this.loose = null;
      this.things?.letGo();
    }
    this.put({ held });
  }

  private loose: Vector3 | null = null;
  /** Puts the hand `along` mm up its line, as drawn, or takes it off to `loose`. The same place is
   * always the same reading, to the millimetre the page shows. */
  moveReach(reach: Reach, along: number | null, loose: Vector3 | null = null): void {
    this.loose = along === null ? loose : null;
    this.setFar(reach, along === null ? null : readAt(Math.max(reach.near, Math.min(reach.end, along))));
  }

  setFar(reach: Reach, mm: number | null): void {
    const { step = 0.001 } = reach.param;
    const grain = Math.max(1, Math.round(step * 1000));
    const to = mm === null ? null : Math.min(reach.far, Math.max(reach.near, Math.round(mm / grain) * grain));
    this.touched.add(reach.ref);
    if (this.state.far[reach.ref] !== to) this.put({ far: { ...this.state.far, [reach.ref]: to } });
  }

  setLight(lux: number): void {
    this.touched.add(LIGHT);
    if (this.state.light !== lux) this.put({ light: lux });
  }
  /** What a hand moves and the session has not heard of yet. */
  private readonly touched = new Set<Ref>();

  /** Takes on what the session says, when something else than this page's hand changed it. */
  private follow(frame: FrameMessage, now: number): void {
    if (this.busy || this.again.size > 0 || now - this.sentAt < 400) return;
    let { far, light } = this.state;
    for (const reach of this.reaches) {
      const value = frame.params?.[reach.channel];
      if (value === undefined || this.touched.has(reach.ref) || this.state.held === reach.ref) continue;
      const mm = this.read(reach, value);
      if (far[reach.ref] === mm) continue;
      far = { ...far, [reach.ref]: mm };
      this.sent.delete(reach.param.ref);
    }
    const lux = this.lit < 0 ? undefined : frame.world?.[this.lit];
    if (lux !== undefined && !this.touched.has(LIGHT) && this.state.held !== LIGHT && light !== lux) {
      light = lux;
      this.sent.delete("light");
    }
    if (far !== this.state.far || light !== this.state.light) this.put({ far, light });
  }

  take(): void {
    if (!this.state.inHand) this.put({ inHand: true });
  }

  lean(lean: Lean): void {
    this.put({ lean });
  }

  /** The hand lets go. The build stays as it was held, as everything else a hand moves does. */
  drop(): void {
    this.put({ inHand: false });
  }

  /** Lays the build on the bench at once, for a view that moves its parts. */
  flat(): void {
    this.put({ lean: FLAT, inHand: false });
    this.build.position.set(0, 0, 0);
    this.build.quaternion.identity();
    this.build.updateMatrix();
    this.lift = 0;
    this.layCable();
  }

  /** Moves the build toward how it is held, `ms` later. True while it moves. */
  step(ms: number): boolean {
    const { lean, inHand, far, held } = this.state;
    for (const reach of this.reaches) this.place(reach, far[reach.ref] ?? null, 1 - Math.exp(-ms / (held === reach.ref ? 28 : 110)), held === reach.ref ? this.loose : null);
    this.things?.step(ms, held === LIGHT ? null : held);
    const up = inHand || leanAngle(lean) > 0;
    const want = leanTurn(lean);
    const { position, quaternion } = this.build;
    const off = quaternion.angleTo(want);
    const rise = up ? 1 : 0;
    if (off < 1e-5 && Math.abs(this.lift - rise) < 1e-3) {
      if (this.lift === rise && quaternion.equals(want)) return false;
      quaternion.copy(want);
      this.lift = rise;
    } else {
      // Close behind a hand, and slower back to the bench.
      quaternion.slerp(want, 1 - Math.exp(-ms / (inHand ? 45 : 85))).normalize();
      this.lift += (rise - this.lift) * (1 - Math.exp(-ms / (up ? 90 : 70)));
    }
    // The lowest corner stays off the bench, so nothing goes through it at any lean.
    let low = Number.POSITIVE_INFINITY;
    const at = new Vector3();
    for (const corner of this.corners) low = Math.min(low, at.copy(corner).sub(this.pivot).applyQuaternion(quaternion).y);
    position.copy(this.pivot).applyQuaternion(quaternion).negate().add(this.pivot);
    position.y += -low + LIFT_MM * this.lift;
    this.build.updateMatrix();
    return true;
  }

  /** Shows `visit` each corner of the build where it is held now. False while it lies flat. */
  readonly leaned = (visit: (corner: Vector3) => void): boolean => {
    if (leanAngle(this.state.lean) < 1 && this.lift < 0.02) return false;
    const at = new Vector3();
    for (const corner of this.corners) visit(at.copy(corner).applyMatrix4(this.build.matrix));
    return true;
  };

  /** Lets the soft ends of the cables lie where the build has them now. */
  layCable(): void {
    this.build.updateMatrixWorld(true);
    for (const tail of this.tails) tail.lay(this.pivot.y);
  }

  /** Sends what the sensors feel now, when it changed. One round of `set`s is in flight at a time. */
  feel(frame: FrameMessage | null, now: number, send: (command: Command) => Promise<Reply | null>): void {
    if (frame === null || frame.state === "stopped" || frame.state === "faulted") return;
    this.follow(frame, now);
    const { held } = this.state;
    this.things?.feel(frame, now, held === LIGHT ? null : held, send);
    if (this.busy || now - this.sentAt < SEND_MS) return;
    const wants: { key: string; value: number; command: Command }[] = [];
    for (const { ref: part, at, gyro } of this.tilts) {
      const world = this.build.matrix.clone().multiply(at);
      // The part files take hundredths of a g today.
      const accel = feltGravity(world).map((value) => Math.round(value * 100) / 100 + 0);
      const rates = gyro.next(new Quaternion().setFromRotationMatrix(new Matrix4().extractRotation(world)), frame.t_ps / 1e9);
      if (!this.felt && this.build.quaternion.w === 1) continue;
      this.felt = true;
      for (const [k, axis] of (["x", "y", "z"] as const).entries()) {
        for (const [ref, value, rest] of [
          [`${part}.accel_${axis}`, accel[k] as number, axis === "z" ? 1 : 0],
          [`${part}.gyro_${axis}`, rates[k] as number, 0],
        ] as [Ref, number, number][]) {
          wants.push({ key: ref, value, command: { cmd: "set", ref, value, ...(rest === value ? {} : { rest }) } as Command });
        }
      }
    }
    for (const reach of this.reaches) {
      if (!this.touched.has(reach.ref)) continue;
      const mm = this.state.far[reach.ref] ?? null;
      const { ref, max = 10 } = reach.param;
      // Past the sensor's own reach nothing answers it.
      const value = mm === null ? Math.min(max, 5) : mm / 1000;
      wants.push({ key: ref, value, command: { cmd: "set", ref, value } as Command });
    }
    const { light } = this.state;
    if (light !== null && this.touched.has(LIGHT)) wants.push({ key: "light", value: light, command: { cmd: "set", quantity: "light", value: light } as Command });
    const fresh = wants.filter(({ key, value }) => this.sent.get(key) !== value);
    const again = [...this.again].filter(([key]) => !fresh.some((each) => each.key === key));
    if (this.state.held === null) this.touched.clear();
    if (fresh.length + again.length === 0) return;
    this.busy = true;
    this.sentAt = now;
    this.again.clear();
    const { sent } = this;
    void Promise.all([
      ...again.map(([, command]) => send(command)),
      ...fresh.map(({ key, value, command }) => {
        sent.set(key, value);
        this.note(command);
        return send(command).then((reply) => {
          if (reply === null || !reply.ok) sent.delete(key);
        });
      }),
    ]).finally(() => {
      this.busy = false;
    });
  }
}

/** The drawn part `ref` names. */
export function objectOf(built: DrawnScene, ref: Ref): Object3D | null {
  let found: Object3D | null = null;
  built.root.updateMatrixWorld(true);
  built.root.traverse((object) => {
    const tag = tagOf(object);
    if (found === null && tag?.instance !== undefined && tag.ref === ref) found = object;
  });
  return found;
}
