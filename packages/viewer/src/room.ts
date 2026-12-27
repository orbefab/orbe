// What a hand does with the build in the room around it. The build can be taken off the bench and
// leaned, and a tilt sensor on it feels the bench's down and the turn. A wooden block can stand in
// front of a distance sensor. This file holds where they are and what each sensor feels there, and
// sends that as `set`s. In a real version the session would work it out.
//
// The bench is the viewer's world: mm, +Y up.

import { Box3, type BufferGeometry, Group, Matrix4, Mesh, type Object3D, Quaternion, Ray, Vector3 } from "three";
import { type DrawnScene, tagOf } from "./draw";
import type { Command, FrameMessage, Ref, Reply, SceneMessage, Vec3 } from "./protocol";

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

/** The half angle of what an HC-SR04 hears, and how far. */
const EAR = 15 * DEG;
const FAR_MM = 4000;

/** How far the nearest thing inside the sensor's cone is, in mm, or null for nothing. The block is
 * a box as tall as the beam. */
export function heard(from: Vector3, along: Vector3, block: Box3): number | null {
  let near: number | null = null;
  const hit = new Vector3();
  for (let k = -8; k <= 8; k += 1) {
    const way = along.clone().applyAxisAngle(UP, (k / 8) * EAR);
    if (new Ray(from, way).intersectBox(block, hit) === null) continue;
    const far = hit.distanceTo(from);
    if (far < FAR_MM && (near === null || far < near)) near = far;
  }
  return near;
}

/** The parts that feel the room, by their id in the catalog. A part file would say this itself. */
const FEELS_TILT: readonly string[] = ["gy-521", "mpu6050"];
const HEARS: readonly string[] = ["hc-sr04"];
/** Where the HC-SR04's two cans end, in its part frame. */
const CANS: Vec3 = [0, -12, 12.6];

/** The block's half size in mm: a wooden offcut. */
export const BLOCK: Vec3 = [24, 24, 9];
/** How close to the sensor the block can stand, and how far off, in mm. */
const NEAREST = 20;
const FARTHEST = 300;
const ASIDE = 90;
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

export interface Block {
  readonly ref: Ref;
  /** Where the sensor's cans end, and which way they face. */
  readonly from: Vector3;
  readonly along: Vector3;
  readonly across: Vector3;
  readonly floor: number;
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
  /** How far the sensor hears the block, in mm, or null for nothing. */
  readonly distance: number | null;
  /** The block has been moved, so the page and not the scene says the distance. */
  readonly placed: boolean;
  readonly blockHeld: boolean;
}

export class Room {
  /** Holds everything drawn of the build, posed as the hand has it. */
  readonly build = new Group();
  /** The block, by its middle. */
  readonly offcut = new Group();
  /** The tilt sensor's ref and the distance sensor, when the scene has them. */
  tilts: Ref | null = null;
  hears: Block | null = null;

  private state: RoomState = { lean: FLAT, inHand: false, kept: false, accel: [0, 0, 1], gyro: [0, 0, 0], distance: null, placed: false, blockHeld: false };
  private readonly listeners = new Set<() => void>();
  private pivot = new Vector3();
  private corners: Vector3[] = [];
  private lift = 0;
  private tails: Tail[] = [];
  private sensor = new Matrix4();
  private gyro = new Gyro();
  private sent = new Map<Ref, number>();
  private busy = false;
  private sentAt = 0;
  private felt = false;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  get = (): RoomState => this.state;
  private put(next: Partial<RoomState>): void {
    this.state = { ...this.state, ...next };
    for (const listener of this.listeners) listener();
  }

  /** Takes a scene just built, flat on its bench. */
  open(scene: SceneMessage, built: DrawnScene): void {
    this.build.position.set(0, 0, 0);
    this.build.quaternion.identity();
    this.build.updateMatrixWorld();
    this.lift = 0;
    this.gyro = new Gyro();
    this.sent.clear();
    this.felt = false;
    const settable = new Set((scene.params ?? []).map((param) => param.ref));
    const all = new Box3();
    for (const { min, max } of built.boxes) all.union(new Box3(new Vector3(...min), new Vector3(...max)));
    // A cable's soft end bends on the bench, so it does not hold the build up.
    this.tails = [];
    const stiff: { min: Vec3; max: Vec3 }[] = [...built.boxes.slice(built.boxes.length - built.wires.length)];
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
    const find = (kinds: readonly string[], param: string) =>
      scene.instances.find((each) => kinds.includes(each.part) && settable.has(`@${each.name}.${param}`));
    const imu = find(FEELS_TILT, "accel_x");
    this.tilts = imu === undefined ? null : `@${imu.name}`;
    if (this.tilts !== null) this.sensor.copy(objectOf(built, this.tilts)?.matrixWorld ?? new Matrix4());
    const us = find(HEARS, "distance");
    const cans = us === undefined ? null : objectOf(built, `@${us.name}`);
    this.hears = null;
    if (us !== undefined && cans !== null) {
      const along = new Vector3().setFromMatrixColumn(cans.matrixWorld, 1).negate().normalize();
      this.hears = { ref: `@${us.name}`, from: new Vector3(...CANS).applyMatrix4(cans.matrixWorld), along, across: new Vector3().crossVectors(UP, along).normalize(), floor: all.min.y - 0.5 };
      this.park();
    }
    this.put({ lean: FLAT, inHand: false, kept: false, accel: [0, 0, 1], gyro: [0, 0, 0], distance: null, placed: false, blockHeld: false });
  }

  /** Stands the block beside the cone, where the sensor does not hear it. */
  park(): void {
    const { hears } = this;
    if (hears === null) return;
    this.stand(34, 58);
  }

  /** The place `far` mm in front of the sensor and `aside` mm to its side. */
  private stand(far: number, aside: number): void {
    const { hears } = this;
    if (hears === null) return;
    this.offcut.position.copy(hears.from).addScaledVector(hears.along, far + BLOCK[2]).addScaledVector(hears.across, aside);
    this.offcut.position.y = hears.floor + BLOCK[1];
  }

  take(): void {
    if (!this.state.inHand) this.put({ inHand: true });
  }

  lean(lean: Lean): void {
    this.put({ lean });
  }

  /** The hand lets go. The build lands flat unless it is kept where it is. */
  drop(): void {
    this.put(this.state.kept ? { inHand: false } : { inHand: false, lean: FLAT });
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

  holdBlock(held: boolean): void {
    this.put({ blockHeld: held });
  }

  /** Moves the block to a point of the bench, clear of the build. */
  moveBlock(to: Vector3): void {
    const { hears } = this;
    if (hears === null) return;
    const off = to.clone().sub(hears.from);
    const far = Math.min(FARTHEST, Math.max(NEAREST, off.dot(hears.along) - BLOCK[2]));
    const side = Math.max(-ASIDE, Math.min(ASIDE, off.dot(hears.across)));
    this.stand(far, Math.abs(side) < 4 ? 0 : side);
    this.listen();
  }

  /** Stands the block `mm` in front of the sensor, or beside the cone for null. */
  setDistance(mm: number | null): void {
    if (mm === null) this.park();
    else this.stand(Math.min(FARTHEST, Math.max(NEAREST, mm)), 0);
    this.listen();
  }

  private listen(): void {
    const { hears, offcut: { position: block } } = this;
    if (hears === null) return;
    const size = new Vector3(...BLOCK);
    const mm = heard(hears.from, hears.along, new Box3(block.clone().sub(size), block.clone().add(size)));
    this.put({ placed: true, distance: mm });
  }

  /** Moves the build toward how it is held, `ms` later. True while it moves. */
  step(ms: number): boolean {
    const { lean, inHand, kept } = this.state;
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

  /** Lets the soft ends of the cables lie where the build has them now. */
  layCable(): void {
    this.build.updateMatrixWorld(true);
    for (const tail of this.tails) tail.lay(this.pivot.y);
  }

  /** Sends what the sensors feel now, when it changed. One round of `set`s is in flight at a time. */
  feel(frame: FrameMessage | null, now: number, send: (command: Command) => Promise<Reply | null>): void {
    if (frame === null || this.busy || now - this.sentAt < SEND_MS || frame.state === "stopped" || frame.state === "faulted") return;
    const wants: [Ref, number, number][] = [];
    if (this.tilts !== null) {
      const world = this.build.matrix.clone().multiply(this.sensor);
      const turned = new Quaternion().setFromRotationMatrix(new Matrix4().extractRotation(world));
      // The part files take hundredths of a g and whole centimetres today.
      const accel = feltGravity(world).map((value) => Math.round(value * 100) / 100 + 0) as unknown as Vec3;
      const gyro = this.gyro.next(turned, frame.t_ps / 1e9);
      if (!this.felt && accel[2] === 1) return;
      this.felt = true;
      for (const [k, axis] of (["x", "y", "z"] as const).entries()) {
        wants.push([`${this.tilts}.accel_${axis}`, accel[k] as number, axis === "z" ? 1 : 0]);
        wants.push([`${this.tilts}.gyro_${axis}`, gyro[k] as number, 0]);
      }
      const { accel: a, gyro: g } = this.state;
      if (accel.some((value, k) => value !== a[k]) || gyro.some((value, k) => value !== g[k])) this.put({ accel, gyro });
    }
    if (this.hears !== null && this.state.placed) {
      const { distance } = this.state;
      const far = distance === null ? 5 : Math.round(distance / 10) / 100;
      wants.push([`${this.hears.ref}.distance`, far, far]);
    }
    const fresh = wants.filter(([ref, value]) => this.sent.get(ref) !== value);
    if (fresh.length === 0) return;
    this.busy = true;
    this.sentAt = now;
    const { sent } = this;
    void Promise.all(
      fresh.map(([ref, value, rest]) => {
        sent.set(ref, value);
        return send({ cmd: "set", ref, value, ...(rest === value ? {} : { rest }) } as Command).then((reply) => {
          if (reply === null || !reply.ok) sent.delete(ref);
        });
      })
    ).finally(() => {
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
