// What a page knows of the current in each link of the scene, and how the links make paths. The
// engine solves every number here. This file averages them over what an eye can follow and names
// what it cannot say.

import type { CurrentsNow, Link, Vec3 } from "./protocol";

/** How the page draws the current. Each says the way, the amount and the numbers. */
export type CurrentStyle = "arrows" | "light" | "stripes" | "path";
export const CURRENT_STYLES: readonly CurrentStyle[] = ["arrows", "light", "stripes", "path"];

/** The least current a style draws, in amperes. An input pin leaks less than this. */
export const LEAST_A = 2e-6;
/** The current the styles draw largest, in amperes. */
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
  return `${scaled.toFixed(scaled >= 99.5 ? 0 : scaled >= 9.95 ? 0 : scaled >= 0.995 ? 1 : 2)} ${unit}`;
}

/** The current of each link as the page shows it. */
export class Flows {
  /** On average, in amperes, positive from a link's first end to its second. */
  readonly mean: Float64Array;
  private readonly square: Float64Array;
  private data: readonly number[] = [];
  /** What the latest frames brought, oldest first, and when each came, in ms. */
  private frames: { readonly now: number; readonly currents: CurrentsNow }[] = [];

  constructor(readonly links: readonly Link[]) {
    this.mean = new Float64Array(links.length);
    this.square = new Float64Array(links.length);
  }

  /** A frame has brought currents. */
  get known(): boolean {
    return this.frames.length > 0;
  }

  /** Takes a frame's currents, which came at `now` ms. */
  take(currents: CurrentsNow, now: number): void {
    // The first covers no time, so the next one stands in for it.
    if (this.frames[0]?.currents.over_ps === 0) this.frames = [];
    this.frames.push({ now, currents });
    let whole = this.frames.reduce((sum, frame) => sum + frame.currents.over_ps, 0);
    for (;;) {
      const [oldest, next] = this.frames;
      if (oldest === undefined || next === undefined) break;
      const left = whole - oldest.currents.over_ps;
      if (left < OVER_PS && now - oldest.now < OVER_MS) break;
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
    this.data = currents.data ?? [];
  }

  state(k: number): FlowState {
    if (this.links[k]?.shared === true) return "splits";
    if (this.data.includes(k)) return "data";
    const mean = Math.abs(this.mean[k] ?? 0);
    const rms = Math.sqrt(this.square[k] ?? 0);
    if (rms > mean * CANCELS && rms > LEAST_A) return "swings";
    if (mean < LEAST_A) return "none";
    return rms > mean * BURSTS ? "bursts" : "flows";
  }

  /** What the page says of link `k`, as one line and what explains it. */
  words(k: number): { readonly line: string; readonly why?: string } {
    const link = this.links[k];
    const mean = this.mean[k] ?? 0;
    const [from, to] = (mean < 0 ? [link?.ends[1], link?.ends[0]] : [link?.ends[0], link?.ends[1]]).map((end) => (end ?? "").slice(1));
    const way = `${from} to ${to}`;
    switch (this.state(k)) {
      case "flows":
        return { line: amps(mean), why: way };
      case "bursts":
        return { line: `${amps(mean)} on average`, why: `it comes and goes, ${way}` };
      case "swings":
        return { line: `${amps(Math.sqrt(this.square[k] ?? 0))} back and forth`, why: "it cancels out on average" };
      case "none":
        return Math.abs(mean) < 1e-8 ? { line: "No current" } : { line: `${amps(mean)}, too little to draw` };
      case "splits":
        return { line: "Current unknown", why: "it splits between wires that join the same two places" };
      case "data":
        return { line: "Data", why: "orbe passes the bytes on whole, so it has no current for this wire" };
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
export interface Step {
  readonly link: number;
  readonly ahead: boolean;
  readonly from: number;
}

/** Links one after another with no branch between, so one current runs through them all. */
export interface Path {
  readonly steps: readonly Step[];
  readonly length: number;
}

/** Joins the links whose lines meet end to end, two at a place, into paths. A link with no line or
 * with no current to know stays out of every other's path. */
export function pathsOf(links: readonly Link[], lines: readonly Line[]): Path[] {
  const key = (point: Vec3) => point.map((value) => Math.round(value * 20)).join(" ");
  const meet = new Map<string, number[]>();
  const ends = lines.map(({ points }, k) => {
    if (points.length < 2) return null;
    const pair = [key(points[0] as Vec3), key(points[points.length - 1] as Vec3)] as const;
    for (const end of pair) meet.set(end, [...(meet.get(end) ?? []), k]);
    return pair;
  });
  const next = (place: string, link: number): number | undefined => {
    const all = meet.get(place) ?? [];
    if (all.length !== 2 || links[link]?.shared === true) return undefined;
    const other = all[0] === link ? all[1] : all[0];
    return other === undefined || other === link || links[other]?.shared === true ? undefined : other;
  };
  const used = new Set<number>();
  const paths: Path[] = [];
  for (const [k, pair] of ends.entries()) {
    if (pair === null || used.has(k)) continue;
    // Back to where the path starts, then along it.
    let start = { link: k, ahead: true };
    for (const seen = new Set([k]); ; ) {
      const [a, b] = ends[start.link] as readonly [string, string];
      const place = start.ahead ? a : b;
      const before = next(place, start.link);
      if (before === undefined || seen.has(before)) break;
      seen.add(before);
      start = { link: before, ahead: (ends[before] as readonly [string, string])[1] === place };
    }
    const steps: Step[] = [];
    let from = 0;
    for (let at: { link: number; ahead: boolean } | undefined = start; at !== undefined && !used.has(at.link); ) {
      used.add(at.link);
      steps.push({ ...at, from });
      from += lines[at.link]?.length ?? 0;
      const [a, b] = ends[at.link] as readonly [string, string];
      const place: string = at.ahead ? b : a;
      const after = next(place, at.link);
      at = after === undefined ? undefined : { link: after, ahead: (ends[after] as readonly [string, string])[0] === place };
    }
    paths.push({ steps, length: from });
  }
  return paths;
}

/** Two currents this near each other, as a share of the larger, are one current. */
const SAME = 0.03;

export const sameSize = (one: number, other: number) => Math.abs(one - other) <= SAME * Math.max(one, other);

/** Puts the paths one current runs through in a row into one group, strongest first: through a
 * part, and past a branch that takes next to none of it. So a loop has one number however many
 * wires it takes. A path that carries nothing known is in no group. */
export function seriesOf(flows: Flows, paths: readonly Path[]): { readonly paths: readonly number[]; readonly amperes: number }[] {
  const size = paths.map(({ steps }) => {
    const lead = steps.find(({ link }) => ["flows", "bursts"].includes(flows.state(link)));
    return lead === undefined ? 0 : Math.abs(flows.mean[lead.link] as number);
  });
  const up = paths.map((_, k) => k);
  const root = (k: number): number => (up[k] === k ? k : root(up[k] as number));
  // The paths that meet at each hole and each part.
  const at = new Map<string, Set<number>>();
  for (const [p, { steps }] of paths.entries()) {
    if (size[p] === 0) continue;
    for (const { link } of steps) {
      const { kind, ends } = flows.links[link] as Link;
      const last = kind === "leg" || kind === "pin" ? ((ends[1] as string).split(".")[0] as string) : (ends[1] as string);
      for (const end of [ends[0] as string, last]) at.set(end, (at.get(end) ?? new Set()).add(p));
    }
  }
  for (const meet of at.values()) {
    for (const p of meet) {
      const like = [...meet].filter((other) => sameSize(size[p] as number, size[other] as number));
      if (like.length === 2) up[root(like[0] as number)] = root(like[1] as number);
    }
  }
  const groups = new Map<number, number[]>();
  for (const [p, amperes] of size.entries()) if (amperes > 0) groups.set(root(p), [...(groups.get(root(p)) ?? []), p]);
  return [...groups.values()].map((each) => ({ paths: each, amperes: Math.max(...each.map((p) => size[p] as number)) })).sort((one, other) => other.amperes - one.amperes);
}
