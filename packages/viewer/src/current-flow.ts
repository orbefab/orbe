// What a page knows of the current in each link of the scene, and how the links make paths. The
// engine solves every number here. This file averages them over what an eye can follow, and names
// what it cannot say.

import type { CurrentLink, CurrentLinks, CurrentsNow, Vec3 } from "./protocol";

/** The least current the page draws, in amperes. An input pin leaks less than this. */
export const LEAST_A = 2e-6;
/** The current the page draws largest, in amperes. */
const MOST_A = 1;
/** The shown current is the mean over at least this much simulated time, or this much on the wall
 * when the session runs slower. A lamp dimmed 490 times a second reads steady, and in slow motion
 * its pulses show. */
const OVER_PS = 1.6e11;
const OVER_MS = 300;
/** Root mean square over mean from which a current comes in bursts. */
const BURSTS = 1.15;
/** Root mean square over mean from which it goes back and forth and nearly cancels. */
const CANCELS = 50;

/** What the page can say of one link. `splits` and `data` are the two it has no number for. */
export type FlowState = "flows" | "bursts" | "swings" | "none" | "splits" | "data";

/** How strong a current is from 0 at {@link LEAST_A} to 1 at {@link MOST_A}, in equal steps for
 * each ten times as much. */
export function strength(amperes: number): number {
  const at = Math.log10(Math.max(Math.abs(amperes), LEAST_A) / LEAST_A) / Math.log10(MOST_A / LEAST_A);
  return Math.min(1, at);
}

/** The current as a person reads it, with two or three digits. */
export function amps(amperes: number): string {
  const size = Math.abs(amperes);
  const [scale, unit] = size >= 0.9995 ? [1, "A"] : size >= 0.9995e-3 ? [1e3, "mA"] : [1e6, "µA"];
  const scaled = size * scale;
  return `${scaled.toFixed(scaled >= 9.95 ? 0 : scaled >= 0.995 ? 1 : 2)} ${unit}`;
}

/** The current of each link as the page shows it. */
export class Flows {
  readonly links: readonly CurrentLink[];
  /** On average, in amperes, positive from a link's first end to its second. */
  readonly mean: Float64Array;
  private readonly square: Float64Array;
  private now: CurrentsNow;
  /** What the latest frames brought, oldest first, and when each came, in ms. */
  private frames: { readonly at: number; readonly currents: CurrentsNow }[] = [];
  /** How many times what it shows has changed, and what it showed then. */
  changes = 0;
  private shown = "";
  /** Called after each {@link take}. */
  taken: (() => void) | null = null;

  constructor({ links, now }: CurrentLinks, at: number) {
    this.links = links;
    this.mean = new Float64Array(links.length);
    this.square = new Float64Array(links.length);
    this.now = now;
    this.take(now, at);
  }

  /** Takes a frame's currents, which came at `at` ms. */
  take(currents: CurrentsNow, at: number): void {
    // The first covers no time, so the next one stands in for it.
    if (this.frames[0]?.currents.over_ps === 0) this.frames = [];
    this.frames.push({ at, currents });
    this.now = currents;
    let whole = this.frames.reduce((sum, frame) => sum + frame.currents.over_ps, 0);
    for (;;) {
      const [oldest, next] = this.frames;
      if (oldest === undefined || next === undefined) break;
      const left = whole - oldest.currents.over_ps;
      if (left < OVER_PS && at - oldest.at < OVER_MS) break;
      this.frames.shift();
      whole = left;
    }
    this.mean.fill(0);
    this.square.fill(0);
    for (const { currents: each } of this.frames) {
      const share = whole === 0 ? 1 : each.over_ps / whole;
      for (let k = 0; k < this.links.length; k += 1) {
        this.mean[k] = (this.mean[k] as number) + (each.mean[k] ?? 0) * share;
        this.square[k] = (this.square[k] as number) + (each.rms[k] ?? 0) ** 2 * share;
      }
    }
    const shown = this.links.map((_, k) => (this.runs(k) ? (this.mean[k] as number).toPrecision(2) : this.state(k))).join();
    if (shown !== this.shown) this.changes += 1;
    this.shown = shown;
    this.taken?.();
  }

  state(k: number): FlowState {
    if (this.links[k]?.splits === true) return "splits";
    if (this.now.mean[k] == null) return "data";
    const mean = Math.abs(this.mean[k] ?? 0);
    const rms = Math.sqrt(this.square[k] ?? 0);
    if (rms > mean * CANCELS && rms > LEAST_A) return "swings";
    if (mean < LEAST_A) return "none";
    return rms > mean * BURSTS ? "bursts" : "flows";
  }

  /** It carries current one way, which arrows show. */
  runs(k: number): boolean {
    const state = this.state(k);
    return state === "flows" || state === "bursts";
  }

  /** What the page says of link `k`, as one line and what explains it. */
  words(k: number): { readonly line: string; readonly why?: string } {
    const mean = this.mean[k] ?? 0;
    const ends = (this.links[k]?.ends ?? []).map((end) => end.slice(1));
    const way = (mean < 0 ? [...ends].reverse() : ends).join(" to ");
    switch (this.state(k)) {
      case "flows":
        return { line: amps(mean), why: way };
      case "bursts":
        return { line: `${amps(mean)} on average`, why: `It comes and goes, ${way}` };
      case "swings":
        return { line: `${amps(Math.sqrt(this.square[k] ?? 0))} back and forth`, why: "It cancels out on average" };
      case "none":
        return Math.abs(mean) < 1e-8 ? { line: "No current" } : { line: `${amps(mean)}, too little to draw` };
      case "splits":
        return { line: "No number here", why: "The current splits between wires that join the same two places" };
      case "data":
        return { line: "No number here", why: "This wire carries data, which orbe passes on whole" };
    }
  }
}

/** One link's line in the picture: its points, how far along the line each is, and its length. */
export interface Line {
  readonly points: readonly Vec3[];
  readonly at: readonly number[];
  readonly length: number;
}

export function lineOf(points: readonly Vec3[]): Line {
  const at = [0];
  for (let k = 1; k < points.length; k += 1) {
    const [a, b] = [points[k - 1] as Vec3, points[k] as Vec3];
    at.push((at[k - 1] as number) + Math.hypot(b[0] - a[0], b[1] - a[1], b[2] - a[2]));
  }
  return { points, at, length: at[at.length - 1] ?? 0 };
}

/** One link of a path. `ahead` is whether the path runs from its first end to its second, and
 * `from` how far along the path it starts. */
interface Step {
  readonly link: number;
  readonly ahead: boolean;
  readonly from: number;
}

/** Links one after another with no branch between, so one current runs through them all. */
export interface Path {
  readonly steps: readonly Step[];
  readonly length: number;
}

/** Joins the links that meet end to end, two at a place, into paths. `ends` is where each starts and
 * ends, or null for one that is not drawn, and `lengths` how long its line is. One that splits stays
 * out of every other's path. */
export function pathsOf(links: readonly CurrentLink[], ends: readonly (readonly [Vec3, Vec3] | null)[], lengths: readonly number[]): Path[] {
  const meet = new Map<string, number[]>();
  const places = ends.map((pair, k) => {
    const names = pair?.map((point) => point.map((value) => Math.round(value * 20)).join(" ")) as [string, string] | undefined;
    for (const name of names ?? []) meet.set(name, [...(meet.get(name) ?? []), k]);
    return names;
  });
  /** The link after `link` past the end of it the path leaves by. */
  const next = ({ link, ahead }: { link: number; ahead: boolean }) => {
    const place = places[link]?.[ahead ? 1 : 0] as string;
    const all = meet.get(place) ?? [];
    const other = all.find((each) => each !== link);
    if (all.length !== 2 || other === undefined || links[link]?.splits === true || links[other]?.splits === true) return undefined;
    return { link: other, ahead: places[other]?.[0] === place };
  };
  const used = new Set<number>();
  const paths: Path[] = [];
  for (const [k, pair] of places.entries()) {
    if (pair === undefined || used.has(k)) continue;
    // Back to where the path starts, then along it.
    let start = { link: k, ahead: false };
    for (const seen = new Set([k]); ; ) {
      const before = next(start);
      if (before === undefined || seen.has(before.link)) break;
      seen.add(before.link);
      start = before;
    }
    const steps: Step[] = [];
    let from = 0;
    for (let at: typeof start | undefined = { link: start.link, ahead: !start.ahead }; at !== undefined && !used.has(at.link); at = next(at)) {
      used.add(at.link);
      steps.push({ ...at, from });
      from += lengths[at.link] ?? 0;
    }
    paths.push({ steps, length: from });
  }
  return paths;
}

/** Two currents this near each other, as a share of the larger, are one current. */
const SAME = 0.03;
export const sameSize = (one: number, other: number) => Math.abs(one - other) <= SAME * Math.max(one, other);

/** One current, the link that says it, and the paths it runs through in a row. */
export interface Series {
  readonly paths: readonly number[];
  readonly link: number;
  readonly amperes: number;
}

/** Puts the paths one current runs through in a row into one group, strongest first: through a
 * part, and past a branch that takes next to none of it. So a loop has one number however many
 * wires it takes. A path that carries nothing known is in no group. */
export function seriesOf(flows: Flows, paths: readonly Path[]): Series[] {
  const lead = paths.map(({ steps }) => steps.find(({ link }) => flows.runs(link))?.link ?? -1);
  const size = lead.map((link) => Math.abs(flows.mean[link] ?? 0));
  const up = paths.map((_, k) => k);
  const root = (k: number): number => (up[k] === k ? k : root(up[k] as number));
  // The paths that meet at each hole and each part.
  const at = new Map<string, Set<number>>();
  for (const [p, { steps }] of paths.entries()) {
    if (size[p] === 0) continue;
    for (const { link } of steps) for (const end of flows.links[link]?.ends ?? []) at.set(end, (at.get(end) ?? new Set()).add(p));
  }
  for (const meet of at.values()) {
    for (const p of meet) {
      const like = [...meet].filter((other) => sameSize(size[p] as number, size[other] as number));
      if (like.length === 2) up[root(like[0] as number)] = root(like[1] as number);
    }
  }
  const groups = new Map<number, number[]>();
  for (const [p, amperes] of size.entries()) if (amperes > 0) groups.set(root(p), [...(groups.get(root(p)) ?? []), p]);
  return [...groups.values()]
    .map((each) => {
      const most = each.reduce((a, b) => ((size[b] as number) > (size[a] as number) ? b : a));
      return { paths: each, link: lead[most] as number, amperes: size[most] as number };
    })
    .sort((one, other) => other.amperes - one.amperes);
}
