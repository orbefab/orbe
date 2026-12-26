// How a piece goes in: from out of the picture to just over its place, then in. A wire's two ends
// go in one after the other, and it keeps its length all the way.

import { BoxGeometry, CatmullRomCurve3, Color, type Group, type Mesh, type MeshStandardMaterial, Quaternion, TubeGeometry, Vector3 } from "three";
import type { DrawnWire } from "../draw";
import { HOUSING_MM, HOUSING_WIDTH_MM, INSERT_MM, WIRE_RADIUS_MM } from "../wire-mesh";

export const clamp = (x: number, low = 0, high = 1) => Math.min(high, Math.max(low, x));
export const mix = (a: number, b: number, share: number) => a + (b - a) * share;
/** Starts and stops at rest. */
export const smooth = (share: number) => {
  const u = clamp(share);
  return u * u * u * (u * (6 * u - 15) + 10);
};

const UP = new Vector3(0, 1, 0);
/** Seconds before the first piece moves, over the way in, for the push, and of the next piece's
 * start before this one's end. */
const LEAD = 0.7;
const CARRY = 1.05;
const PUSH = 0.6;
const OVERLAP = 0.35;
/** How far over its hole a lead waits, in mm. */
const OVER = 13;

/** Where a wire's end is and the way it points, away from its hole. */
export interface End {
  readonly at: Vector3;
  readonly axis: Vector3;
}
type Ends = readonly [End, End];

const POINTS = 56;

/** The shape a wire of `length` takes between two ends: straight out of each housing, and a bow
 * between that takes up what is left. */
function bow(ends: Ends, length: number): Vector3[] {
  const [a, b] = ends.map((end) => end.at.clone().addScaledVector(end.axis, 9)) as [Vector3, Vector3];
  const want = Math.max(length, a.distanceTo(b) + 1);
  let points: Vector3[] = [];
  const draw = (high: number) => {
    const c = a.clone().addScaledVector(ends[0].axis, high);
    const d = b.clone().addScaledVector(ends[1].axis, high);
    points = [];
    let long = 0;
    for (let k = 0; k <= POINTS; k += 1) {
      const t = k / POINTS;
      const u = 1 - t;
      const point = new Vector3().addScaledVector(a, u * u * u).addScaledVector(c, 3 * u * u * t).addScaledVector(d, 3 * u * t * t).addScaledVector(b, t * t * t);
      long += k === 0 ? 0 : point.distanceTo(points[k - 1] as Vector3);
      points.push(point);
    }
    return long;
  };
  let low = 0;
  let high = length * 1.4;
  for (let n = 0; n < 14; n += 1) {
    const middle = (low + high) / 2;
    if (draw(middle) < want) low = middle;
    else high = middle;
  }
  return points;
}

/** A wire that can be anywhere between a hand and its own route, which the session worked out. */
export class LooseWire {
  readonly home: Ends;
  /** Where its ends are now. */
  ends: Ends;
  readonly length: number;
  private readonly bend: readonly Vector3[];
  private posed = "";

  constructor(
    wire: DrawnWire,
    readonly group: Group,
    private readonly tube: Mesh,
    private readonly plugs: readonly Group[],
  ) {
    this.home = wire.ends.map(({ at, axis }) => ({ at: new Vector3(...at), axis: new Vector3(...axis) })) as unknown as Ends;
    this.ends = this.home;
    const curve = new CatmullRomCurve3(wire.points.map((point) => new Vector3(...point)), false, "centripetal");
    this.length = curve.getLength();
    const own = bow(this.home, this.length);
    this.bend = curve.getPoints(POINTS).map((point, k) => point.sub(own[k] as Vector3));
    this.pose(this.home, 1);
  }

  /** Draws it between `ends`. `near` is 1 on the session's route and 0 on a free bow. */
  pose(ends: Ends, near: number): void {
    const key = [...ends.flatMap(({ at, axis }) => [...at.toArray(), ...axis.toArray()]), near].map((x) => x.toFixed(3)).join();
    if (key === this.posed) return;
    this.posed = key;
    this.ends = ends;
    const points = bow(ends, this.length).map((point, k) => {
      point.addScaledVector(this.bend[k] as Vector3, near);
      point.y = Math.max(point.y, WIRE_RADIUS_MM);
      return point;
    });
    this.tube.geometry.dispose();
    this.tube.geometry = new TubeGeometry(new CatmullRomCurve3(points, false, "centripetal"), 72, WIRE_RADIUS_MM, 8);
    ends.forEach(({ at, axis }, k) => {
      this.plugs[k]?.position.copy(at);
      this.plugs[k]?.quaternion.setFromUnitVectors(UP, axis);
    });
  }

  dispose(): void {
    this.tube.geometry.dispose();
  }
}

export const housing = new BoxGeometry(HOUSING_WIDTH_MM, HOUSING_MM, HOUSING_WIDTH_MM).translate(0, HOUSING_MM / 2 - INSERT_MM, 0);
/** The pin of a lead that goes into a board, which shows until it is in. */
export const pin = new BoxGeometry(0.62, 8, 0.62).translate(0, -4, 0);

interface Leg {
  readonly takes: number;
  from: number;
  /** The end that is in once this leg is over. */
  readonly lands?: 0 | 1;
}
interface WireLeg extends Leg {
  readonly to: Ends;
  readonly near: number;
  readonly hop: number;
}
interface PartLeg extends Leg {
  readonly to: Vector3;
}

/** One piece's way in, on its step's own clock, in seconds. */
export interface Move {
  readonly piece: string;
  readonly start: number;
  readonly end: number;
  /** When each end of a wire is in, or when a part is. */
  readonly lands: readonly [number, number];
  /** Puts the piece where it is at `t`. */
  place(t: number): void;
}

function timed(legs: readonly Leg[], start: number): { end: number; lands: [number, number] } {
  let at = start;
  const lands: [number, number] = [Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY];
  for (const leg of legs) {
    leg.from = at;
    at += leg.takes;
    if (leg.lands !== undefined) lands[leg.lands] = at;
  }
  return { end: at, lands };
}

const over = ({ at, axis }: End, by: number): End => ({ at: at.clone().addScaledVector(axis, by), axis });
const flat = ({ axis }: End) => Math.abs(axis.y) < 0.5;
const turned = (a: Vector3, b: Vector3, share: number) => a.clone().applyQuaternion(new Quaternion().slerp(new Quaternion().setFromUnitVectors(a, b), share));

/** One end goes in while the other waits over its own place, then the other. The end on a loose
 * part goes last, since a hand holds that one. */
export function wireMove(piece: string, wire: LooseWire, start: number): Move {
  const { home } = wire;
  const first = flat(home[0]) && !flat(home[1]) ? 1 : 0;
  const second = first === 0 ? 1 : 0;
  const both = (one: End, other: End): Ends => (first === 0 ? [one, other] : [other, one]);
  const [a, b] = [home[first], home[second]];
  const wait: End = { axis: b.axis, at: b.at.clone().addScaledVector(b.axis, flat(b) ? 24 : 30).add(flat(b) ? new Vector3(0, 18, 0) : new Vector3(0, 0, 6)) };
  const step = (end: End) => (flat(end) ? 8 : OVER);
  const above = both(over(a, step(a)), wait);
  const entry = above.map(({ at, axis }) => ({ axis, at: at.clone().add(new Vector3(0, 210, 16)) })) as unknown as Ends;
  const legs: WireLeg[] = [
    { to: above, takes: CARRY, near: 0, hop: 0, from: 0 },
    { to: both(a, wait), takes: PUSH, near: 0, hop: 0, lands: first, from: 0 },
    { to: both(a, over(b, step(b))), takes: CARRY * 0.75, near: 1, hop: 6, from: 0 },
    { to: home, takes: PUSH, near: 1, hop: 0, lands: second, from: 0 },
  ];
  const { end, lands } = timed(legs, start);
  return {
    piece,
    start,
    end,
    lands,
    place(t) {
      wire.group.visible = t > start;
      let now = entry;
      let near = 0;
      for (const leg of legs) {
        const raw = (t - leg.from) / leg.takes;
        if (raw <= 0) break;
        const share = smooth(raw);
        const hop = Math.sqrt(Math.max(0, Math.sin(Math.PI * share))) * leg.hop;
        now = now.map((each, k) => {
          const to = leg.to[k] as End;
          const at = each.at.clone().lerp(to.at, share);
          at.y += hop;
          return { at, axis: turned(each.axis, to.axis, share) };
        }) as unknown as Ends;
        near = mix(near, leg.near, share);
        if (raw < 1) break;
      }
      wire.pose(now, near);
    },
  };
}

/** How a part goes in: down into holes, down onto the table, or along `way` into a socket. */
export type Goes = { readonly how: "holes" | "table"; readonly deep: number } | { readonly how: "socket"; readonly way: Vector3 };

/** `put` takes the part's distance from its place, in the viewer's world. */
export function partMove(piece: string, goes: Goes, start: number, put: (away: Vector3 | null) => void): Move {
  const way = goes.how === "socket" ? goes.way : new Vector3(0, -1, 0);
  const back = goes.how === "socket" ? 30 : goes.deep + (goes.how === "table" ? 8 : OVER);
  const hover = way.clone().multiplyScalar(-back);
  const entry = way.clone().multiplyScalar(goes.how === "socket" ? -190 : -230);
  const legs: PartLeg[] = [
    { to: hover, takes: CARRY, from: 0 },
    { to: new Vector3(), takes: PUSH * (back > 20 ? 1.35 : 1), lands: 0, from: 0 },
  ];
  const { end } = timed(legs, start);
  return {
    piece,
    start,
    end,
    lands: [end, end],
    place(t) {
      if (t <= start) {
        put(null);
        return;
      }
      const away = entry.clone();
      for (const leg of legs) {
        const raw = (t - leg.from) / leg.takes;
        if (raw <= 0) break;
        away.lerp(leg.to, smooth(raw));
      }
      put(away);
    },
  };
}

/** The moves of a step, one piece after the other, and when the last one is in. */
export function schedule(makers: readonly ((start: number) => Move)[]): { moves: readonly Move[]; landed: number } {
  let at = LEAD;
  const moves = makers.map((make, k) => {
    const move = make(at);
    at = move.end - (k < makers.length - 1 ? OVERLAP : 0);
    return move;
  });
  return { moves, landed: moves.length === 0 ? 0 : at };
}

/** The stage's colour, which a piece that steps back fades toward. A material keeps its uniforms for
 * good, so there is one, and each viewer on the page has the same stage. */
export const ground = { value: new Color() };

/** Lets `material` fade toward the stage, and gives how much, from 0 to 1. */
export function paleOf(material: MeshStandardMaterial): { value: number } {
  const had = material.userData.orbePale as { value: number } | undefined;
  if (had !== undefined) return had;
  const pale = { value: 0 };
  material.userData.orbePale = pale;
  material.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, { pale, ground });
    shader.fragmentShader = shader.fragmentShader
      .replace("void main() {", "uniform float pale;\nuniform vec3 ground;\nvoid main() {")
      .replace("#include <opaque_fragment>", "#include <opaque_fragment>\n\tgl_FragColor.rgb = mix( gl_FragColor.rgb, ground, pale );");
  };
  material.customProgramCacheKey = () => "orbe-pale";
  material.needsUpdate = true;
  return pale;
}
