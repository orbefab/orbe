import { describe, expect, it } from "vitest";
import { amps, Flows, LEAST_A, lineOf, pathsOf, seriesOf, strength } from "./current-flow";
import type { Link, Vec3 } from "./protocol";

const link = (a: string, b: string, shared = false): Link => ({ kind: "wire", ends: [`@${a}`, `@${b}`], ...(shared ? { shared } : {}) });

describe("Flows", () => {
  it("says which way a current goes and how much, whichever way the link is written", () => {
    const flows = new Flows([link("a", "b"), link("c", "d")]);
    flows.take({ over_ps: 0, mean: [0.019, -0.019], rms: [0.019, 0.019] }, 0);
    expect(flows.words(0)).toEqual({ line: "19 mA", why: "a to b" });
    expect(flows.words(1)).toEqual({ line: "19 mA", why: "d to c" });
  });

  it("gives no number for a link in a loop or on a bus whose bytes pass whole", () => {
    const flows = new Flows([link("a", "b", true), link("c", "d")]);
    flows.take({ over_ps: 0, mean: [0, 0], rms: [0, 0], data: [1] }, 0);
    expect(flows.state(0)).toBe("splits");
    expect(flows.state(1)).toBe("data");
    for (const k of [0, 1]) expect(flows.words(k).line).not.toMatch(/\d/);
  });

  it("settles fast switching to its average, and says it comes in bursts", () => {
    const flows = new Flows([link("a", "b")]);
    for (let k = 0; k < 60; k += 1) flows.take({ over_ps: 1.6e10, mean: [0.05], rms: [0.0707] }, k * 16);
    expect(flows.state(0)).toBe("bursts");
    expect(flows.words(0).line).toBe("50 mA on average");
  });

  it("reads none soon after the current stops, and never calls a stop a swing", () => {
    const flows = new Flows([link("a", "b")]);
    const states = new Set<string>();
    for (let k = 0; k < 60; k += 1) {
      const amperes = k < 30 ? 0.022 : 0;
      flows.take({ over_ps: 2e10, mean: [amperes], rms: [amperes] }, k * 20);
      states.add(flows.state(0));
      if (k === 39) expect(flows.words(0)).toEqual({ line: "No current" });
    }
    expect(states).not.toContain("swings");
  });

  it("draws no leak of an input pin, and says it is there", () => {
    const flows = new Flows([link("a", "b")]);
    flows.take({ over_ps: 0, mean: [9e-7], rms: [9e-7] }, 0);
    expect(flows.state(0)).toBe("none");
    expect(flows.words(0).line).toBe("0.90 µA, too little to draw");
  });
});

describe("strength", () => {
  it("grows by the same step for each ten times as much", () => {
    expect(strength(LEAST_A)).toBe(0);
    expect(strength(1)).toBe(1);
    expect(strength(0.01) - strength(0.001)).toBeCloseTo(strength(0.1) - strength(0.01));
  });
  it("writes amperes with their unit", () => {
    expect([1.5, 0.0191, 0.0004744, 0.1339].map(amps)).toEqual(["1.5 A", "19 mA", "474 µA", "134 mA"]);
  });
});

describe("pathsOf", () => {
  const lines = (all: readonly (readonly Vec3[])[]) => all.map((points) => lineOf(points));
  it("joins links end to end whichever way each is written, and stops at a branch", () => {
    const links = [link("a", "b"), link("c", "b"), link("c", "d"), link("d", "e"), link("d", "f")];
    const at: Record<string, Vec3> = { a: [0, 0, 0], b: [10, 0, 0], c: [20, 0, 0], d: [30, 0, 0], e: [30, 0, 9], f: [30, 0, -9] };
    const paths = pathsOf(links, lines(links.map(({ ends }) => ends.map((end) => at[end.slice(1)] as Vec3))));
    expect(paths.map(({ steps }) => steps.map(({ link: k, ahead }) => (ahead ? k : -k)))).toEqual([[0, -1, 2], [3], [4]]);
    expect(paths[0]?.length).toBe(30);
  });
  it("leaves a link in a loop by itself", () => {
    const links = [link("a", "b"), link("b", "c", true)];
    const paths = pathsOf(links, lines([[[0, 0, 0], [1, 0, 0]], [[1, 0, 0], [2, 0, 0]]]));
    expect(paths).toHaveLength(2);
  });
});

describe("seriesOf", () => {
  const leg = (hole: string, lead: string): Link => ({ kind: "leg", ends: [`@${hole}`, `@${lead}`] });
  // One path for each link: a wire into a resistor, a wire out of it, and a branch to a gate.
  const links = [leg("bb.a1", "r1.1"), leg("bb.a5", "r1.2"), leg("bb.a5", "q1.gate"), leg("bb.a9", "q1.drain")];
  const paths = links.map((_, link) => ({ steps: [{ link, ahead: true, from: 0 }], length: 5 }));
  const of = (mean: number[]) => {
    const flows = new Flows(links);
    flows.take({ over_ps: 0, mean, rms: mean.map(Math.abs) }, 0);
    return seriesOf(flows, paths).map((group) => ({ paths: [...group.paths].sort(), amperes: group.amperes }));
  };

  it("gives one group to a current that passes through a part, strongest first", () => {
    expect(of([0.019, -0.019, 0.0005, 0.022])).toEqual([
      { paths: [3], amperes: 0.022 },
      { paths: [0, 1], amperes: 0.019 },
      { paths: [2], amperes: 0.0005 },
    ]);
  });

  it("keeps two currents apart where they differ, and leaves out what carries none", () => {
    expect(of([0.02, -0.019, 0, 0]).map((group) => group.paths)).toEqual([[0], [1]]);
  });
});
