// What a hand does with the build in the room around it. The build can be taken off the bench and
// leaned, and a tilt sensor on it feels the bench's down and the turn. A wooden thing goes along the
// line straight out of a distance sensor, and the light over the bench goes up and down. This file
// holds where they are and what each sensor feels there, and sends that as `set`s. In a real version
// the session would work it out.
//
// The bench is the viewer's world: mm, +Y up.

import { Box3, type BufferGeometry, Group, Matrix4, Mesh, type Object3D, Quaternion, Raycaster, Vector3 } from "three";
import { type DrawnScene, tagOf } from "./draw";
import { type Prop, propOf, SPAN } from "./props";
import type { Command, FrameMessage, LiveParam, Ref, Reply, SceneMessage, Vec3, WorldName } from "./protocol";
import { type AirName, type Gauge, type Station, stationOf } from "./station";

const UP = new Vector3(0, 1, 0);
const DEG = Math.PI / 180;

/** How the build is held, in degrees: which side is down, and how far it is turned from above.
 * `side` is positive with the right side down, and `front` with the near side down. */
export interface Lean {
  readonly side: number;
  readonly front: number;
  readonly turn: number;
}

export const FLAT: Lean = { side: 0, front: 0, turn: 0 };
export const leanAngle = ({ side, front }: Lean) => Math.hypot(side, front);

/** The turn that `lean` gives the build. Turned first about its own up, then leaned over the bench. */
export function leanTurn({ side, front, turn }: Lean, into = new Quaternion()): Quaternion {
  const angle = Math.hypot(side, front);
  into.setFromAxisAngle(UP, turn * DEG);
  if (angle < 1e-6) return into;
  const axis = new Vector3().crossVectors(UP, new Vector3(side / angle, 0, front / angle));
  return into.premultiply(new Quaternion().setFromAxisAngle(axis, angle * DEG));
}

/** How near flat, on edge or along one side a drag must come to settle there, in degrees. */
const CATCH = 3;
export const MOST = 90;

/** The lean a drag asks for, held to a quarter turn, and caught at flat, on edge and straight to a
 * side, where a hand would feel it line up. */
export function caught(side: number, front: number, turn: number): Lean {
  const angle = Math.hypot(side, front);
  if (angle < CATCH) return { side: 0, front: 0, turn };
  let to = Math.min(angle, MOST);
  if (MOST - to < CATCH) to = MOST;
  let towards = Math.atan2(front, side);
  const square = Math.round(towards / (Math.PI / 2)) * (Math.PI / 2);
  if (Math.abs(towards - square) * to < CATCH) towards = square;
  const tidy = (value: number) => Math.round(value * 10) / 10 + 0;
  return { side: tidy(to * Math.cos(towards)), front: tidy(to * Math.sin(towards)), turn };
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

/** The parts that feel the room, by their id in the catalog: what each senses, and for a distance
 * where its face lies and which way it looks, in its part frame. A part file would say this itself. */
interface Senses {
  readonly tilt?: true;
  readonly distance?: Eye & { readonly most: number };
  readonly motion?: Eye;
  readonly air?: readonly WorldName[];
}
interface Eye {
  readonly face: Vec3;
  readonly looks: Vec3;
}
const SENSES: Readonly<Record<string, Senses>> = {
  "gy-521": { tilt: true },
  mpu6050: { tilt: true },
  "hc-sr04": { distance: { face: [0, -12, 12.6], looks: [0, -1, 0], most: 4000 } },
  "hc-sr501": { motion: { face: [0, 0, 19.2], looks: [0, 0, 1] } },
  "ldr-5mm": { air: ["light"] },
  tmp36: { air: ["temperature"] },
  "thermistor-ntc-10k": { air: ["temperature"] },
  ds18b20: { air: ["temperature"] },
  dht22: { air: ["temperature", "humidity"] },
  "gy-bme280": { air: ["temperature", "humidity", "pressure"] },
  "gy-bmp280": { air: ["temperature", "pressure"] },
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
/** How far in front of a motion sensor's lens a hand waves, in mm. It is a place to put it, and says
 * nothing of how far the lens sees. */
const WAVE_MM = 44;
/** How high a hand lifts the build off the bench. */
const LIFT_MM = 16;
/** Leaned this far when the hand lets go, the build has fallen over and stays there. */
const FALLEN = 80;

const SEND_MS = 33;
/** How high the sun goes over the board with the thermometer, in mm. */
const TALLER = 104;
const LEVEL = new Matrix4();

/** Gives a mesh a geometry of its own to bend, and back the one it had. */
class Soft {
  private had: BufferGeometry | null = null;
  private own: BufferGeometry | null = null;
  private mesh: Mesh | null = null;

  /** True when `mesh` wears a geometry this has not seen, as when the scene dressed it in another. */
  take(mesh: Mesh): boolean {
    if (mesh.geometry === this.own) return false;
    this.mesh = mesh;
    this.had = mesh.geometry;
    this.own = mesh.geometry.clone();
    mesh.geometry = this.own;
    return true;
  }
  free(): void {
    if (this.mesh !== null && this.had !== null && this.mesh.geometry === this.own) this.mesh.geometry = this.had;
    this.own?.dispose();
    this.own = null;
  }
}

/** A cable's soft end: where each of its points lies on the build, and the middle of the cable there. */
class Tail {
  readonly soft = new Soft();
  private rest = new Float32Array();
  private middles: Vector3[] = [];

  constructor(private readonly mesh: Mesh) {}

  /** Lays what would go through the bench on top of it, as a real cable bends where it lands. */
  lay(floor: number): void {
    const { mesh } = this;
    if (this.soft.take(mesh)) {
      this.rest = (mesh.geometry.getAttribute("position").array as Float32Array).slice();
      const slices = new Map<number, { sum: Vector3; count: number }>();
      const point = new Vector3();
      const at: number[] = [];
      mesh.geometry.computeBoundingBox();
      const { min, max } = mesh.geometry.boundingBox as Box3;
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
    const position = mesh.geometry.getAttribute("position");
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

/** A part's soft wire, from the board in a hand to a part that stays on the bench. */
class Lead {
  readonly soft = new Soft();
  private rest = new Float32Array();
  /** How far along the wire each point lies, 0 on the board and 1 at the part that stays. */
  private share: number[] = [];

  constructor(
    private readonly index: number,
    private readonly points: readonly Vector3[],
  ) {}

  /** Bends it between its two ends, with the board leaned by `build` and the bench at `floor`. */
  bend(wires: Object3D, build: Matrix4, back: Matrix4, floor: number): void {
    const [mesh, first, last] = (wires.children[this.index]?.children ?? []) as [Mesh?, Object3D?, Object3D?];
    if (mesh === undefined) return;
    if (this.soft.take(mesh)) {
      this.rest = (mesh.geometry.getAttribute("position").array as Float32Array).slice();
      const at = new Vector3();
      this.share = [];
      for (let k = 0; k < this.rest.length; k += 3) {
        at.fromArray(this.rest, k);
        let [best, near] = [0, Number.POSITIVE_INFINITY];
        this.points.forEach((point, n) => {
          const off = point.distanceToSquared(at);
          if (off < near) [best, near] = [n, off];
        });
        const along = best / (this.points.length - 1);
        this.share.push(this.still ? 1 : along * along * (3 - 2 * along));
      }
    }
    const position = mesh.geometry.getAttribute("position");
    const [here, there] = [new Vector3(), new Vector3()];
    for (let k = 0; k < this.share.length; k += 1) {
      here.fromArray(this.rest, 3 * k);
      there.copy(here).applyMatrix4(back);
      here.lerp(there, this.share[k] as number).applyMatrix4(build);
      here.y = Math.max(here.y, floor + 0.8);
      here.applyMatrix4(back);
      position.setXYZ(k, here.x, here.y, here.z);
    }
    position.needsUpdate = true;
    mesh.geometry.computeBoundingSphere();
    for (const end of this.still ? [first, last] : [this.turned ? first : last]) {
      if (end === undefined) continue;
      end.matrixAutoUpdate = false;
      end.matrix.copy(back).multiply(new Matrix4().compose(end.position, end.quaternion, end.scale));
      end.matrixWorldNeedsUpdate = true;
    }
  }
  /** Which end of the drawn wire stays on the bench. */
  turned = false;
  /** Both ends stay. */
  still = false;
}

/** A sensor that sees what is in front of it, and the thing a hand holds there. All of it is on the
 * build as it lies flat, and goes with the build unless the sensor lies on the bench by itself. */
export interface Reach {
  /** How far away the thing is, or only that something moves there. */
  readonly senses: "distance" | "motion";
  /** The sensor lies on the bench beside the board a hand leans. */
  readonly apart: boolean;
  readonly ref: Ref;
  readonly param: LiveParam;
  readonly channel: number;
  readonly hold: Prop;
  /** The sensor's face, and the way it looks. */
  readonly from: Vector3;
  readonly along: Vector3;
  /** Where the thing waits, beside the line. */
  readonly rest: Vector3;
  /** From here to there in mm the thing goes, and past the end nothing is there. */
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

/** What the agent says about trying its project. Without it every part stands for itself. */
export interface Story {
  /** One line that says what to try. */
  readonly say?: string;
  /** What comes first, by ref, or by name for what the whole bench has, such as `light`. */
  readonly first?: readonly string[];
  readonly things?: Readonly<Record<string, { readonly name?: string; readonly from?: number; readonly to?: number; readonly hold?: Prop }>>;
}

/** What {@link Room} tells the page, a new value whenever it changes. */
export interface RoomState {
  readonly lean: Lean;
  /** A hand has the build. */
  readonly inHand: boolean;
  /** It stays leaned with no hand on it. */
  readonly kept: boolean;
  readonly accel: Vec3;
  readonly gyro: Vec3;
  /** How far away the thing in front of each sensor is, in mm, or null for nothing there. */
  readonly far: Readonly<Record<Ref, number | null>>;
  /** The light on the bench, in lux, or null when no part here sees light. */
  readonly light: number | null;
  /** What the board with the thermometer shows. */
  readonly weather: Readonly<Partial<Record<AirName, number>>>;
  /** The sensor whose thing a hand holds, the sun, or a gauge of the air. */
  readonly held: Ref | typeof LIGHT | null;
}

export const LIGHT = "@world-light" as Ref;
const REST: RoomState = { lean: FLAT, inHand: false, kept: false, accel: [0, 0, 1], gyro: [0, 0, 0], far: {}, light: null, weather: {}, held: null };
export const airRef = (name: AirName) => `@world-${name}` as Ref;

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
  /** The tilt sensor's ref, the distance sensors and the light, when the scene has them. */
  tilts: Ref | null = null;
  reaches: readonly Reach[] = [];
  arc: Arc | null = null;
  station: Station | null = null;
  /** The parts that stay on the bench when a hand leans the board. */
  private stays = new Map<Ref, { readonly object: Object3D; readonly flat: Matrix4 }>();
  private leads: Lead[] = [];
  /** The tilt sensor lies on the bench at its own cable, so a hand takes it and not the board. */
  alone: Box3 | null = null;
  /** Whether a hand on `ref` leans the build. */
  moves = (ref: Ref): boolean => !this.stays.has(`@${ref.slice(1).split(".")[0]}`);
  /** What a hand can change of the air, beside the light. */
  air: ReadonlySet<string> = new Set();
  story: Story = {};
  /** While the steps show, only the build is there. */
  away = false;
  /** Goes up whenever what is here to change is another. */
  version = 0;

  private state: RoomState = REST;
  private readonly listeners = new Set<() => void>();
  private pivot = new Vector3();
  private corners: Vector3[] = [];
  private lift = 0;
  private tails: Tail[] = [];
  private sensor = new Matrix4();
  private gyro = new Gyro();
  private sent = new Map<string, number>();
  private busy = false;
  private sentAt = 0;
  private felt = false;
  private starts = new Map<string, number>();
  /** What a hand has set, with the value the scene started it at, and what a changed scene must hear
   * again. */
  private readonly set = new Map<string, { readonly value: number; readonly start: number }>();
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

  private last: { readonly scene: SceneMessage; readonly built: DrawnScene } | null = null;
  /** Takes what the agent says about the project, or that it says nothing. */
  tell(story: Story): void {
    if (story === this.story) return;
    this.story = story;
    if (this.last !== null) this.open(this.last.scene, this.last.built);
  }

  clear(away: boolean): void {
    this.away = away;
    this.put({});
  }

  /** Takes a scene just built, flat on its bench. What a hand did to the one before stays, where the
   * new one has the same thing. */
  open(scene: SceneMessage, built: DrawnScene): void {
    const { lean, kept, inHand } = this.state;
    const held = this.tilts;
    this.last = { scene, built };
    this.version += 1;
    for (const { soft } of [...this.tails, ...this.leads]) soft.free();
    this.build.position.set(0, 0, 0);
    this.build.quaternion.identity();
    this.build.updateMatrixWorld();
    this.lift = 0;
    this.gyro = new Gyro();
    this.sent.clear();
    this.felt = false;
    this.startWith(scene);
    const params = scene.params ?? [];
    const settable = new Set(params.map((param) => param.ref));
    const all = new Box3();
    for (const { min, max } of built.boxes) all.union(new Box3(new Vector3(...min), new Vector3(...max)));
    // A cable's soft end bends on the bench, so it does not hold the build up.
    this.tails = [];
    const wires = built.boxes.slice(built.boxes.length - built.wires.length);
    const imu = scene.instances.find((each) => SENSES[each.part]?.tilt === true && settable.has(`@${each.name}.accel_x`));
    this.tilts = imu === undefined ? null : `@${imu.name}`;
    const crossing = this.split(scene, built);
    const stiff: { min: Vec3; max: Vec3; ref?: Ref }[] = wires.filter((_, k) => !crossing.has(k));
    for (const { name, part } of scene.instances) {
      const whole = objectOf(built, `@${name}`);
      if (whole === null) continue;
      whole.traverse((mesh) => {
        if (!(mesh instanceof Mesh) || !mesh.visible) return;
        mesh.geometry.boundingBox ?? mesh.geometry.computeBoundingBox();
        const box = new Box3().copy(mesh.geometry.boundingBox as Box3).applyMatrix4(mesh.matrixWorld);
        const local = new Box3().copy(mesh.geometry.boundingBox as Box3).applyMatrix4(mesh.matrixWorld.clone().premultiply(whole.matrixWorld.clone().invert()));
        if (part.startsWith("usb-cable") && local.min.x < -40) this.tails.push(new Tail(mesh));
        else stiff.push({ min: box.min.toArray(), max: box.max.toArray(), ref: `@${name}` });
      });
    }
    this.corners = stiff.filter(({ ref }) => ref === undefined || this.moves(ref)).flatMap(({ min, max }) =>
      [0, 1, 2, 3, 4, 5, 6, 7].map((k) => new Vector3(k & 1 ? max[0] : min[0], k & 2 ? max[1] : min[1], k & 4 ? max[2] : min[2]))
    );
    const board = new Box3().setFromPoints(this.corners);
    this.pivot.set((board.min.x + board.max.x) / 2, all.min.y, (board.min.z + board.max.z) / 2);
    if (this.tilts !== null) this.sensor.copy(objectOf(built, this.tilts)?.matrixWorld ?? new Matrix4());

    const taken = stiff.map(({ min, max }) => new Box3(new Vector3(...min), new Vector3(...max)));
    const reaches: Reach[] = [];
    for (const { name, part } of scene.instances) {
      const { distance, motion } = SENSES[part] ?? {};
      const eye = distance ?? motion;
      const senses = distance === undefined ? "motion" : "distance";
      const channel = params.findIndex((param) => param.ref === `@${name}.${senses}`);
      const whole = eye === undefined || channel < 0 ? null : objectOf(built, `@${name}`);
      if (eye === undefined || whole === null) continue;
      const reach = this.reachOf(built, whole, `@${name}`, params[channel] as LiveParam, channel, { most: WAVE_MM, ...eye }, senses, all.min.y - 0.5, taken);
      if (reach !== null) {
        reaches.push(reach);
        const [x, y] = SPAN[reach.hold];
        taken.push(new Box3(reach.rest.clone().add(new Vector3(-x, -1, -y)), reach.rest.clone().add(new Vector3(x, 40, y))));
      }
    }
    this.reaches = reaches;
    const air = new Set(scene.instances.flatMap(({ part }) => SENSES[part]?.air ?? []));
    this.air = air;
    const light = (scene.world ?? []).findIndex((each) => each.name === "light");
    const said = this.story.things?.light;
    const station = stationOf(scene.world ?? [], air, (name) => this.story.things?.[name]);
    if (station !== null) this.stand(station, board, all, taken);
    this.station = station;
    // The sun goes over the board with the thermometer.
    const behind = station !== null && station.object.position.z < all.min.z;
    const wide = Math.max(62, (board.max.x - board.min.x) * 0.55);
    this.arc =
      light < 0 || !air.has("light")
        ? null
        : { channel: light, middle: new Vector3(this.pivot.x, all.min.y + 8, all.min.z - (behind ? 30 : 16)), wide, high: Math.max(all.max.y - all.min.y + 12, wide * 0.72, behind ? TALLER : 0), from: said?.from ?? 0, to: said?.to ?? scene.world?.[light]?.max ?? 100000 };

    const far = Object.fromEntries(reaches.map((reach) => [reach.ref, this.read(reach, this.set.get(reach.param.ref)?.value ?? reach.param.start)])) as Record<Ref, number | null>;
    for (const reach of reaches) this.place(reach, far[reach.ref] ?? null, 1);
    const weather = Object.fromEntries((station?.gauges ?? []).map(({ name, channel }) => [name, this.set.get(name)?.value ?? scene.world?.[channel]?.start ?? 0]));
    const stays = held !== null && held === this.tilts;
    this.put({ ...REST, ...(stays ? { lean, kept, inHand } : {}), far, light: this.arc === null ? null : (this.set.get("light")?.value ?? scene.world?.[light]?.start ?? 0), weather });
  }

  /** Tells the parts on the board a hand leans from those that lie on the bench at their own wires,
   * and gives the wires that go from one to the other. */
  private split(scene: SceneMessage, built: DrawnScene): ReadonlySet<number> {
    for (const { object } of this.stays.values()) object.matrixAutoUpdate = true;
    this.stays.clear();
    this.leads = [];
    this.alone = null;
    const crossing = new Set<number>();
    if (this.tilts === null) return crossing;
    const parts = scene.instances.flatMap(({ name }) => {
      const object = objectOf(built, `@${name}`);
      return object === null || object.parent !== built.root ? [] : [{ ref: `@${name}` as Ref, object, box: new Box3().setFromObject(object).expandByScalar(-0.1) }];
    });
    // What stands in a board, or is plugged into what does, goes with it.
    const along = new Set(parts.filter(({ ref }) => ref === this.tilts));
    for (const one of along) for (const each of parts) if (one.box.intersectsBox(each.box)) along.add(each);
    for (const each of parts) {
      if (along.has(each)) continue;
      each.object.updateMatrix();
      this.stays.set(each.ref, { object: each.object, flat: each.object.matrix.clone() });
    }
    if (this.stays.size === 0) return crossing;
    if (along.size === 1) this.alone = [...along][0]?.box.clone() ?? null;
    const near = (at: Vector3) => [...along].some(({ box }) => box.distanceToPoint(at) < 4);
    built.wires.forEach(({ points }, index) => {
      const path = points.map((point) => new Vector3(...point));
      const [from, to] = [near(path[0] as Vector3), near(path.at(-1) as Vector3)];
      if (from && to) return;
      crossing.add(index);
      const lead = new Lead(index, from ? path : [...path].reverse());
      lead.turned = !from;
      // A wire between two parts that stay does not bend, and stays whole.
      if (!from && !to) lead.still = true;
      this.leads.push(lead);
    });
    return crossing;
  }

  /** Stands the board with the thermometer behind the build, or beside it where the lines of the
   * sensors go behind. */
  private stand({ object, size: [wide, tall, deep] }: Station, board: Box3, all: Box3, taken: readonly Box3[]): void {
    const lines = this.reaches.map(({ from, along, end, hold }) => new Box3().setFromPoints([from, from.clone().addScaledVector(along, end)]).expandByScalar(SPAN[hold][0] + 2));
    const spot = new Box3();
    const [middle, behind] = [(board.min.x + board.max.x) / 2, all.min.z - deep - 5];
    const places = [...[0, -30, 30, -60, 60].map((by) => [middle + by, behind] as const), [board.max.x + wide + 12, (board.min.z + board.max.z) / 2] as const, [board.min.x - wide - 40, behind] as const];
    const [x, z] = places.find(([x, z]) => {
      spot.min.set(x - wide, all.min.y, z - deep);
      spot.max.set(x + wide, all.min.y + tall, z + deep);
      return ![...lines, ...taken].some((box) => box.intersectsBox(spot));
    }) ?? [board.max.x + wide + 12, behind] as const;
    object.position.set(x, all.min.y, z);
    object.updateMatrixWorld(true);
  }

  /** Learns what the scene starts at, and which of what a hand had set it must hear again. */
  private startWith(scene: SceneMessage): void {
    this.starts = new Map([...(scene.params ?? []).map(({ ref, start }) => [ref, start] as const), ...(scene.world ?? []).map(({ name, start }) => [name, start] as const)]);
    this.bools = new Set((scene.params ?? []).filter(({ bool }) => bool === true).map(({ ref }) => ref));
    this.again.clear();
    for (const [key, { value, start }] of this.set) {
      if (this.starts.get(key) !== start) this.set.delete(key);
      else this.again.set(key, key.startsWith("@") ? { cmd: "set", ref: key as Ref, value: this.bools.has(key) ? value !== 0 : value } : ({ cmd: "set", quantity: key, value } as Command));
    }
  }

  private bools: ReadonlySet<string> = new Set();

  /** Keeps what a hand set, for the scene that comes after a change. */
  note(command: Command): void {
    if (command.cmd === "set" && "ref" in command && /\.(accel|gyro)_[xyz]$/.test(command.ref)) return;
    if (command.cmd !== "set" || typeof command.value === "string" || ("rest" in command && command.rest !== undefined)) return;
    const key = "quantity" in command ? command.quantity : command.ref;
    const start = this.starts.get(key);
    if (start === undefined) return;
    const value = Number(command.value);
    if (value === start) this.set.delete(key);
    else this.set.set(key, { value, start });
    this.again.delete(key);
    this.put({});
  }

  /** Something is set to other than the scene's own value. */
  changed(): boolean {
    return this.state.kept || this.set.size > 0;
  }

  /** Where the thing in front of the sensor `whole` goes, or null when it looks into the table or at
   * the build's own parts from too near to put anything there. */
  private reachOf(built: DrawnScene, whole: Object3D, ref: Ref, param: LiveParam, channel: number, eye: NonNullable<Senses["distance"]>, senses: Reach["senses"], floor: number, taken: readonly Box3[]): Reach | null {
    const said = this.story.things?.[ref];
    const from = new Vector3(...eye.face).applyMatrix4(whole.matrixWorld);
    const along = new Vector3(...eye.looks).transformDirection(whole.matrixWorld).normalize();
    const hold = said?.hold ?? (along.y > 0.5 ? "hand" : "block");
    const far = senses === "motion" ? 0 : Math.min(eye.most, said?.to === undefined ? eye.most : said.to * 10);
    let end = senses === "motion" ? WAVE_MM : drawnAt(far);
    const table = along.y < -0.05 ? (from.y - floor) / -along.y : Number.POSITIVE_INFINITY;
    const own = new Set<Object3D>();
    whole.traverse((each) => void own.add(each));
    const ray = new Raycaster(from.clone().addScaledVector(along, 1), along);
    const part = ray.intersectObject(built.root, true).find(({ object }) => !own.has(object) && object.visible)?.distance ?? Number.POSITIVE_INFINITY;
    end = Math.min(end, table - 2, part - 2);
    if (end < NEAREST + 12) return null;
    const [x, z, back] = SPAN[hold];
    // Beside the line, on the bench, and clear of what lies there already.
    const flat = new Vector3(along.x, 0, along.z);
    const base = from.clone().setY(floor).addScaledVector(flat, 40);
    const spot = new Box3();
    const at = new Vector3();
    let rest = base.clone();
    search: for (let away = 30; away < 220; away += 6) {
      for (const [dx, dz] of [[-1, 0], [0, 1], [1, 0], [-0.8, 0.8], [0.8, 0.8], [0, -1]] as const) {
        at.copy(base).add(new Vector3(dx * away, 0, dz * away));
        const deep = hold === "block" ? back : z;
        spot.min.set(at.x - x - 5, floor - 1, at.z - deep - 5);
        spot.max.set(at.x + x + 5, floor + 60, at.z + deep + 5);
        if (taken.some((box) => box.intersectsBox(spot))) continue;
        rest = at.clone();
        break search;
      }
    }
    return { senses, apart: !this.moves(ref), ref, param, channel, hold, from, along, rest, near: senses === "motion" ? 0 : Math.max(NEAREST, (said?.from ?? 0) * 10), far, end, prop: this.propFor(ref, hold) };
  }

  private readonly props = new Map<string, Group>();
  private propFor(ref: Ref, hold: Prop): Group {
    const key = `${ref} ${hold}`;
    const prop = this.props.get(key) ?? propOf(hold);
    this.props.set(key, prop);
    return prop;
  }

  /** What the thing stands at when the sensor reads `value`. */
  private read(reach: Reach, value: number): number | null {
    if (reach.senses === "motion") return value === 0 ? null : 0;
    const mm = Math.round(value * 1000);
    return mm > reach.far ? null : mm;
  }

  /** The place of the thing `mm` away, or beside the line for null. `share` is how much of the way
   * there it goes now. */
  private readonly to = { at: new Vector3(), turn: new Quaternion(), basis: new Matrix4() };
  private place(reach: Reach, mm: number | null, share: number, loose: Vector3 | null = null): boolean {
    const { at, turn, basis } = this.to;
    const { prop, from, along, rest, end, hold } = reach;
    const standing = Math.abs(along.y) < 0.5;
    if (mm === null && loose === null) {
      at.copy(rest);
      if (hold === "block") {
        // The block stands on its edge, as it does on the line.
        at.y += SPAN.block[1];
        turn.setFromRotationMatrix(basis.makeBasis(new Vector3(1, 0, 0), new Vector3(0, 0, 1), new Vector3(0, -1, 0)));
      } else if (hold === "cup") {
        turn.identity();
      } else {
        at.y += 0.8;
        turn.identity();
      }
    } else {
      const face = loose ?? at.copy(from).addScaledVector(along, reach.senses === "motion" ? end : Math.min(end, drawnAt(Math.max(mm ?? 0, 4))));
      at.copy(face);
      if (standing && hold === "block") at.y = rest.y + SPAN.block[1];
      // +Y goes on away from the sensor. The fingers point away from the person, or up.
      const tip = standing ? new Vector3(0, 1, 0) : new Vector3(0, 0, -1);
      const back = tip.addScaledVector(along, -tip.dot(along)).normalize().negate();
      const across = new Vector3().crossVectors(along, back);
      turn.setFromRotationMatrix(basis.makeBasis(across, along, back));
      if (reach.senses === "motion" && mm !== null) {
        // It waves by itself, so a hand need not go on moving for somebody to be there.
        const wave = Math.sin(this.clock / 118);
        at.addScaledVector(across, 9 * wave);
        turn.premultiply(new Quaternion().setFromAxisAngle(along, -0.26 * wave));
      }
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

  /** What stands on the bench beside the build, to dress and to light with it. */
  things(): readonly Object3D[] {
    return [...this.reaches.map(({ prop }) => prop), ...(this.station === null ? [] : [this.station.object])];
  }

  reach(ref: Ref | null): Reach | undefined {
    return this.reaches.find((each) => each.ref === ref);
  }

  carry(held: RoomState["held"]): void {
    if (held === null) this.loose = null;
    this.put({ held });
  }

  private loose: Vector3 | null = null;
  /** Puts the thing `along` mm up its line, as drawn, or takes it off to `loose`. The same place is
   * always the same reading, to the millimetre the page shows. */
  moveReach(reach: Reach, along: number | null, loose: Vector3 | null = null): void {
    this.loose = along === null ? loose : null;
    this.setFar(reach, along === null ? null : readAt(Math.max(reach.near, Math.min(reach.end, along))));
  }

  private clock = 0;
  setFar(reach: Reach, mm: number | null): void {
    const { step = 0.001 } = reach.param;
    const grain = Math.max(1, Math.round(step * 1000));
    const to = mm === null ? null : reach.senses === "motion" ? 0 : Math.min(reach.far, Math.max(reach.near, Math.round(mm / grain) * grain));
    this.touched.add(reach.ref);
    if (this.state.far[reach.ref] !== to) this.put({ far: { ...this.state.far, [reach.ref]: to } });
  }

  setLight(lux: number): void {
    this.touched.add(LIGHT);
    if (this.state.light !== lux) this.put({ light: lux });
  }
  setWeather({ name }: Gauge, value: number): void {
    this.touched.add(airRef(name));
    if (this.state.weather[name] !== value) this.put({ weather: { ...this.state.weather, [name]: value } });
  }
  /** What a hand moves and the session has not heard of yet. */
  private readonly touched = new Set<Ref>();

  /** Takes on what the session says, when something else than this page's hand changed it. */
  private follow(frame: FrameMessage, now: number): void {
    if (this.busy || this.again.size > 0 || now - this.sentAt < 400) return;
    let { far, light, weather } = this.state;
    for (const reach of this.reaches) {
      const value = frame.params?.[reach.channel];
      if (value === undefined || this.touched.has(reach.ref) || this.state.held === reach.ref) continue;
      const mm = this.read(reach, value);
      if (far[reach.ref] === mm) continue;
      far = { ...far, [reach.ref]: mm };
      this.sent.delete(reach.param.ref);
    }
    const lux = this.arc === null ? undefined : frame.world?.[this.arc.channel];
    if (lux !== undefined && !this.touched.has(LIGHT) && this.state.held !== LIGHT && light !== lux) {
      light = lux;
      this.sent.delete("light");
    }
    for (const { name, channel } of this.station?.gauges ?? []) {
      const value = frame.world?.[channel];
      if (value === undefined || this.touched.has(airRef(name)) || this.state.held === airRef(name) || weather[name] === value) continue;
      weather = { ...weather, [name]: value };
      this.sent.delete(name);
    }
    if (far !== this.state.far || light !== this.state.light || weather !== this.state.weather) this.put({ far, light, weather });
  }

  take(): void {
    if (!this.state.inHand) this.put({ inHand: true });
  }

  lean(lean: Lean): void {
    this.put({ lean });
  }

  /** The hand lets go. The build lands flat unless it is kept where it is, or fell over. */
  drop(): void {
    const { lean, kept } = this.state;
    const angle = leanAngle(lean);
    if (angle >= FALLEN) this.put({ inHand: false, kept: true });
    else if (angle === 0 && lean.turn === 0) this.put({ inHand: false, kept: false });
    else this.put(kept ? { inHand: false } : { inHand: false, lean: FLAT });
  }

  keep(kept: boolean): void {
    this.put(kept ? { kept } : { kept, lean: this.state.inHand ? this.state.lean : FLAT });
  }

  /** Holds the build at `lean` with no hand on it, as typed numbers and keys do. */
  hold(lean: Lean): void {
    this.put({ lean, kept: leanAngle(lean) > 0 || lean.turn !== 0 });
  }

  /** Lays the build on the bench at once, for a view that moves its parts. */
  flat(): void {
    this.put({ lean: FLAT, inHand: false, kept: false });
    this.build.position.set(0, 0, 0);
    this.build.quaternion.identity();
    this.build.updateMatrix();
    this.lift = 0;
    this.layCable();
  }

  /** Moves the build toward how it is held, `ms` later. True while it moves. */
  step(ms: number): boolean {
    const { lean, inHand, kept, far, held } = this.state;
    this.clock += ms;
    for (const reach of this.reaches) this.place(reach, far[reach.ref] ?? null, 1 - Math.exp(-ms / (held === reach.ref ? 28 : 110)), held === reach.ref ? this.loose : null);
    const up = inHand || kept;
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

  /** Lets the soft ends of the cables lie where the build has them now, and what is beside the board
   * stay on the bench. */
  layCable(): void {
    this.build.updateMatrix();
    if (this.stays.size > 0) {
      const back = this.build.matrix.clone().invert();
      const turn = (this.last as { built: DrawnScene }).built.root.matrix;
      const local = turn.clone().invert().multiply(back).multiply(turn);
      const flat = this.build.matrix.equals(LEVEL);
      for (const { object, flat: at } of this.stays.values()) {
        // The steps move the parts themselves while the build lies flat.
        object.matrixAutoUpdate = flat;
        if (flat) continue;
        object.matrix.multiplyMatrices(local, at);
        object.matrixWorldNeedsUpdate = true;
      }
      const wires = this.build.getObjectByName("stage-wires");
      if (wires !== undefined) for (const lead of this.leads) lead.bend(wires, this.build.matrix, back, this.pivot.y);
    }
    this.build.updateMatrixWorld(true);
    for (const tail of this.tails) tail.lay(this.pivot.y);
  }

  /** Sends what the sensors feel now, when it changed. One round of `set`s is in flight at a time. */
  feel(frame: FrameMessage | null, now: number, send: (command: Command) => Promise<Reply | null>): void {
    if (frame === null || frame.state === "stopped" || frame.state === "faulted") return;
    this.follow(frame, now);
    if (this.busy || now - this.sentAt < SEND_MS) return;
    const wants: { key: string; value: number; command: Command }[] = [];
    if (this.tilts !== null) {
      const world = this.build.matrix.clone().multiply(this.sensor);
      const turned = new Quaternion().setFromRotationMatrix(new Matrix4().extractRotation(world));
      // The part files take hundredths of a g today.
      const accel = feltGravity(world).map((value) => Math.round(value * 100) / 100 + 0) as unknown as Vec3;
      const gyro = this.gyro.next(turned, frame.t_ps / 1e9);
      if (this.felt || accel[2] !== 1) {
        this.felt = true;
        for (const [k, axis] of (["x", "y", "z"] as const).entries()) {
          for (const [ref, value, rest] of [
            [`${this.tilts}.accel_${axis}`, accel[k] as number, axis === "z" ? 1 : 0],
            [`${this.tilts}.gyro_${axis}`, gyro[k] as number, 0],
          ] as [Ref, number, number][]) {
            wants.push({ key: ref, value, command: { cmd: "set", ref, value, ...(rest === value ? {} : { rest }) } as Command });
          }
        }
        const { accel: a, gyro: g } = this.state;
        if (accel.some((value, k) => value !== a[k]) || gyro.some((value, k) => value !== g[k])) this.put({ accel, gyro });
      }
    }
    for (const reach of this.reaches) {
      if (!this.touched.has(reach.ref)) continue;
      const mm = this.state.far[reach.ref] ?? null;
      const { ref, max = 10 } = reach.param;
      if (reach.senses === "motion") {
        wants.push({ key: ref, value: mm === null ? 0 : 1, command: { cmd: "set", ref, value: mm !== null } as Command });
        continue;
      }
      // Past the sensor's own reach nothing answers it.
      const value = mm === null ? Math.min(max, 5) : mm / 1000;
      wants.push({ key: ref, value, command: { cmd: "set", ref, value } as Command });
    }
    const { light } = this.state;
    if (light !== null && this.touched.has(LIGHT)) wants.push({ key: "light", value: light, command: { cmd: "set", quantity: "light", value: light } as Command });
    for (const { name } of this.station?.gauges ?? []) {
      const value = this.state.weather[name];
      if (value !== undefined && this.touched.has(airRef(name))) wants.push({ key: name, value, command: { cmd: "set", quantity: name, value } as Command });
    }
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
