import { describe, expect, it } from "vitest";
import { amps, Flows, LEAST_A, pathsOf, seriesOf, strength } from "./current-flow";
import type { CurrentLink, Vec3 } from "./protocol";

const wire = (a: string, b: string, splits = false): CurrentLink => ({ kind: "wire", ends: [`@${a}`, `@${b}`], ...(splits ? { splits } : {}) });
const now = (mean: (number | null)[], over_ps = 0) => ({ over_ps, mean, rms: mean.map((each) => (each === null ? null : Math.abs(each))) });
const flowsOf = (links: CurrentLink[], mean: (number | null)[]) => new Flows({ links, now: now(mean) }, 0);

describe("Flows", () => {
  it("says which way a current goes and how much, whichever way the link is written", () => {
    const flows = flowsOf([wire("a", "b"), wire("c", "d")], [0.019, -0.019]);
    expect(flows.words(0)).toEqual({ line: "19 mA", why: "a to b" });
    expect(flows.words(1)).toEqual({ line: "19 mA", why: "d to c" });
  });

  it("gives no number for a link in a loop, nor for one the session gives none", () => {
    const flows = flowsOf([wire("a", "b", true), wire("c", "d")], [null, null]);
    expect([0, 1].map((k) => flows.state(k))).toEqual(["splits", "data"]);
    for (const k of [0, 1]) expect(flows.words(k).line).not.toMatch(/\d/);
  });

  it("settles fast switching to its average, and says it comes and goes", () => {
    const flows = flowsOf([wire("a", "b")], [0]);
    for (let k = 0; k < 60; k += 1) flows.take({ over_ps: 1.6e10, mean: [0.05], rms: [0.0707] }, k * 16);
    expect(flows.state(0)).toBe("bursts");
    expect(flows.words(0).line).toBe("50 mA on average");
  });

  it("reads none soon after the current stops, and never calls a stop a swing", () => {
    const flows = flowsOf([wire("a", "b")], [0.022]);
    const states = new Set<string>();
    for (let k = 0; k < 60; k += 1) {
      flows.take(now([k < 30 ? 0.022 : 0], 2e10), k * 20);
      states.add(flows.state(0));
      if (k === 39) expect(flows.words(0)).toEqual({ line: "No current" });
    }
    expect(states).not.toContain("swings");
  });

  it("draws no leak of an input pin, and says it is there", () => {
    const flows = flowsOf([wire("a", "b")], [9e-7]);
    expect(flows.runs(0)).toBe(false);
    expect(flows.words(0).line).toBe("0.90 µA, too little to draw");
  });

  it("counts a change only when what it shows changes, so a steady current asks for no draw", () => {
    const flows = flowsOf([wire("a", "b")], [0.02]);
    const before = flows.changes;
    flows.take(now([0.02001], 2e11), 20);
    expect(flows.changes).toBe(before);
    flows.take(now([0.03], 2e11), 40);
    expect(flows.changes).toBe(before + 1);
  });
});

it("a current's strength grows by the same step for each ten times as much, and its text has a unit", () => {
  expect([strength(LEAST_A), strength(1)]).toEqual([0, 1]);
  expect(strength(0.01) - strength(0.001)).toBeCloseTo(strength(0.1) - strength(0.01));
  expect([1.5, 0.0191, 0.0004744, 0.1339].map(amps)).toEqual(["1.5 A", "19 mA", "474 µA", "134 mA"]);
});

describe("pathsOf", () => {
  const places: Record<string, Vec3> = { a: [0, 0, 0], b: [10, 0, 0], c: [20, 0, 0], d: [30, 0, 0], e: [30, 0, 9], f: [30, 0, -9] };
  const of = (links: CurrentLink[]) => pathsOf(links, links.map(({ ends }) => ends.map((end) => places[end.slice(1)]) as [Vec3, Vec3]), links.map(() => 10));

  it("joins links end to end whichever way each is written, and stops at a branch", () => {
    const paths = of([wire("a", "b"), wire("c", "b"), wire("c", "d"), wire("d", "e"), wire("d", "f")]);
    // Link 1 is written against the way the path runs.
    expect(paths.map(({ steps }) => steps.map(({ link, ahead }) => `${link}${ahead ? "" : " back"}`))).toEqual([["0", "1 back", "2"], ["3"], ["4"]]);
    expect(paths[0]?.length).toBe(30);
  });

  it("leaves a link in a loop by itself, and ends on a ring of links", () => {
    expect(of([wire("a", "b"), wire("b", "c", true)])).toHaveLength(2);
    expect(of([wire("a", "b"), wire("b", "c"), wire("c", "a")]).map(({ steps }) => steps.length)).toEqual([3]);
  });
});

describe("seriesOf", () => {
  const leg = (hole: string, part: string): CurrentLink => ({ kind: "leg", ends: [`@${hole}`, `@${part}`] });
  // One path for each link: into a resistor, out of it, a branch to a gate, and a drain.
  const links = [leg("bb.a1", "r1"), leg("bb.a5", "r1"), leg("bb.a5", "q1"), leg("bb.a9", "q1")];
  const paths = links.map((_, link) => ({ steps: [{ link, ahead: true, from: 0 }], length: 5 }));
  const of = (mean: number[]) => seriesOf(flowsOf(links, mean), paths).map((group) => ({ paths: [...group.paths].sort(), amperes: group.amperes }));

  it("gives one group to a current that passes through a part, strongest first", () => {
    expect(of([0.019, -0.019, 0.0005, 0.022])).toEqual([
      { paths: [3], amperes: 0.022 },
      { paths: [0, 1], amperes: 0.019 },
      { paths: [2], amperes: 0.0005 },
    ]);
  });

  it("keeps two currents apart where they differ, and leaves out what carries none", () => {
    expect(of([0.02, -0.018, 0, 0]).map((group) => group.paths)).toEqual([[0], [1]]);
  });
});
