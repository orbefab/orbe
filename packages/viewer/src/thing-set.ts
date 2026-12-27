// The things around one build as a person moves them: where each one is, and what the session hears
// of it. When something else sets the same input, such as a slider in the list, the thing goes along.

import { Box3, Group, type Matrix4, Vector3 } from "three";
import { TO_THREE } from "./draw";
import { boxProp, handProp, railProp, shapesProp, wallProp } from "./props";
import type { Command, FrameMessage, Ref, Reply, SceneMessage } from "./protocol";
import { sensesNow } from "./senses";
import { boundsOf } from "./solid";
import { Bench, inputText, type Problem, RAIL_MM, readThings, solidsAt, type Thing } from "./things";

const SEND_MS = 33;
/** How long after its last move a thing still counts as moving. */
const MOVING_MS = 600;

/** A thing as it is drawn. */
export interface Placed {
  readonly thing: Thing;
  /** What the viewer calls it while a hand has it. */
  readonly ref: Ref;
  readonly still: Group;
  readonly moving: Group;
  /** The part of both that takes the light of the look. */
  readonly dressed: readonly Group[];
  /** The middle of what moves, in its own frame, and how far it reaches from there. */
  readonly middle: Vector3;
  readonly radius: number;
  /** Where its ball stands, in the same frame. */
  readonly ball: Vector3 | null;
}
interface Going {
  want: number;
  shown: number;
  movedAt: number;
  sent: number | undefined;
  sentAt: number;
  busy: boolean;
  touched: boolean;
}

const stand = (node: Group, pose: Matrix4) => void pose.decompose(node.position, node.quaternion, node.scale);

export const thingRef = (name: string) => `@a thing called ${name}` as Ref;

export class ThingSet {
  /** The scene's frame on the page's bench. */
  readonly root = new Group();
  readonly placed: readonly Placed[];
  readonly problems: readonly Problem[];
  private readonly going = new Map<Ref, Going>();

  constructor(text: string, scene: SceneMessage) {
    const bench = new Bench(scene, sensesNow());
    const { things, problems } = readThings(text, scene, sensesNow(), bench);
    this.problems = problems;
    this.root.rotation.copy(TO_THREE);
    this.root.position.y = bench.floor;
    this.placed = things.map((thing) => this.build(thing));
    this.root.updateMatrixWorld(true);
  }

  private build(thing: Thing): Placed {
    const ref = thingRef(thing.name);
    const [still, moving] = [new Group(), new Group()];
    const dressed: Group[] = [];
    const add = (into: Group, { body, plain }: { body: Group; plain?: Group }) => {
      dressed.push(body);
      into.add(body);
      if (plain !== undefined) into.add(plain);
    };
    const tall = thing.moving[0]?.size[2] ?? 0;
    if (thing.ready === "hand") add(moving, { body: handProp() });
    else if (thing.ready === "wall") add(moving, { body: wallProp(tall) });
    else if (thing.ready === "box") add(moving, { body: boxProp(tall) });
    else if (thing.ready === null) {
      add(moving, shapesProp(thing.moving));
      const stands = shapesProp(thing.still);
      for (const each of [stands.body, stands.plain]) {
        each.matrixAutoUpdate = false;
        each.matrix.copy(thing.base);
      }
      add(still, stands);
    }
    if (thing.rail !== null) {
      const rail = railProp(RAIL_MM, thing.name);
      for (const each of [rail.body, rail.plain]) each.position.copy(thing.rail);
      add(still, rail);
    }
    const box = new Box3();
    for (const { at, size } of thing.moving) for (const x of [-1, 1]) for (const y of [-1, 1]) for (const z of [-1, 1]) box.expandByPoint(new Vector3((x * size[0]) / 2, (y * size[1]) / 2, (z * size[2]) / 2).applyMatrix4(at));
    const middle = box.getCenter(new Vector3());
    const sizes = box.getSize(new Vector3()).toArray().sort((a, b) => b - a) as [number, number, number];
    const share = thing.share(thing.input.start);
    stand(moving, thing.pose(share));
    this.root.add(still, moving);
    this.going.set(ref, { want: share, shown: share, movedAt: Number.NEGATIVE_INFINITY, sent: undefined, sentAt: 0, busy: false, touched: false });
    return { thing, ref, still, moving, dressed, middle, radius: sizes[1] / 2, ball: thing.handle === "ball" ? new Vector3(middle.x, middle.y, box.max.z + 9) : null };
  }

  /** What takes the light of the look. */
  get dressed(): readonly Group[] {
    return this.placed.flatMap((each) => each.dressed);
  }

  /** What the things take up over their whole way, on the page's bench. */
  boxes(): readonly { readonly min: Vector3; readonly max: Vector3 }[] {
    const out: { min: Vector3; max: Vector3 }[] = [];
    const add = ({ min, max }: { min: Vector3; max: Vector3 }) => {
      const box = new Box3(min, max).applyMatrix4(this.root.matrixWorld);
      out.push({ min: box.min, max: box.max });
    };
    this.root.updateWorldMatrix(true, false);
    for (const { thing } of this.placed) {
      for (const share of [0, 0.5, 1]) for (const solid of solidsAt(thing, share)) add(boundsOf(solid));
      for (const solid of solidsAt({ pose: () => thing.base, moving: thing.still }, 0)) add(boundsOf(solid));
      if (thing.rail !== null) add({ min: thing.rail.clone().add(new Vector3(-7, -9, 0)), max: thing.rail.clone().add(new Vector3(RAIL_MM + 7, 9, 9)) });
    }
    return out;
  }

  private of = (ref: Ref) => this.going.get(ref) as Going;
  want = (ref: Ref): number => this.of(ref).want;
  /** Where it is drawn now. */
  shown = (ref: Ref): number => this.of(ref).shown;
  isMoving = (ref: Ref, now: number): boolean => now - this.of(ref).movedAt < MOVING_MS;

  /** A hand puts a thing a share of the way along. It returns what that sets, in words. */
  put({ thing, ref }: Placed, share: number): string {
    const each = this.of(ref);
    // The last bit of the way counts as its end, which a finger seldom meets to the pixel.
    const to = share < 0.01 ? 0 : share > 0.99 ? 1 : share;
    if (Math.abs(to - each.want) > 0.004) each.movedAt = performance.now();
    each.want = to;
    each.touched = true;
    return thing.whileMoving ? "moving" : inputText(thing.input, thing.value(to));
  }

  /** The hand lets go. What has two places goes to the nearer one. */
  letGo(): void {
    for (const { thing, ref } of this.placed) {
      const each = this.of(ref);
      if (thing.snaps && each.touched) each.want = Math.round(each.want);
    }
  }

  /** Goes back to where the session says its inputs are. */
  reset(now: number): void {
    for (const each of this.going.values()) Object.assign(each, { touched: false, sent: undefined, sentAt: now });
  }

  /** Moves what is drawn toward where it goes, `ms` later. */
  step(ms: number, held: Ref | null): void {
    for (const { thing, ref, moving } of this.placed) {
      const each = this.of(ref);
      if (each.shown === each.want) continue;
      const next = each.shown + (each.want - each.shown) * (1 - Math.exp(-ms / (held === ref ? 28 : 110)));
      each.shown = Math.abs(next - each.want) < 5e-4 ? each.want : next;
      stand(moving, thing.pose(each.shown));
    }
  }

  /** Tells the session what changed, and follows what something else set. */
  feel(frame: FrameMessage, now: number, held: Ref | null, send: (command: Command) => Promise<Reply | null>): void {
    for (const { thing, ref } of this.placed) {
      const each = this.of(ref);
      const { input } = thing;
      const is = frame[input.from]?.[input.channel];
      const value = thing.whileMoving ? Number(this.isMoving(ref, now)) : thing.value(each.want);
      if (each.touched) {
        // What the session has already needs no word: it refuses to let go of a button nobody presses.
        if (each.sent === undefined && is === value) each.sent = value;
        if (each.sent === value) {
          if (held !== ref && now - each.sentAt > 400 && !(thing.whileMoving && value === 1)) Object.assign(each, { touched: false, sent: undefined });
        } else if (!each.busy && now - each.sentAt >= SEND_MS) {
          Object.assign(each, { busy: true, sent: value, sentAt: now });
          void send(input.command(value)).then((reply) => {
            each.busy = false;
            // One that got nowhere is not tried over and over.
            if (reply?.ok === false) each.touched = false;
          });
        }
      } else if (!thing.whileMoving && is !== undefined && is !== value && !each.busy && now - each.sentAt > 400) each.want = thing.share(is);
    }
  }
}
