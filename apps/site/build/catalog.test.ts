import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { isEstimate, type PartRecord } from "../src/records.ts";
import { blockSpeeds, type Catalog, modelValues, partCards } from "./catalog.ts";
import { parseJsonc } from "./pictures.ts";

const PARTS = resolve(dirname(fileURLToPath(import.meta.url)), "../../../parts");

/** The path of each object under `node` whose `source` is an estimate. */
function estimates(node: unknown, path: string, out: string[]): string[] {
  if (Array.isArray(node)) {
    node.forEach((child, index) => estimates(child, `${path}[${index}]`, out));
  } else if (typeof node === "object" && node !== null) {
    const source = (node as { source?: unknown }).source;
    if (typeof source === "object" && source !== null && "estimate" in source) out.push(path);
    for (const [key, child] of Object.entries(node)) if (key !== "source") estimates(child, path === "" ? key : `${path}.${key}`, out);
  }
  return out;
}

const sheet = { datasheet: { doc: "Sheet", at: "p3", basis: "typical" } };
const guess = { estimate: { note: "the sheet gives none" } };

describe("modelValues", () => {
  it("names each value by its path and marks the ratings the record lists", () => {
    const values = modelValues({
      kind: "linear_regulator",
      output_voltage: { value: 3.3, unit: "V", source: sheet },
      rail: { dropout_voltage: { value: 0.001, unit: "V", source: guess }, ratings: { current: { value: 0.2, unit: "A", source: sheet } } },
      ratings: {
        power: { value: 0.25, unit: "W", basis: { sustained: { average: "mean", tau: { value: 0.0102, unit: "s", source: guess } } }, source: sheet },
        temperature: { min: { value: -40, unit: "degC", source: sheet }, max: { value: 85, unit: "degC", source: sheet } },
        input_voltage: null,
      },
      pins: { in: "VIN" },
    });
    expect(values.map((value) => [value.path, value.rated ?? false])).toEqual([
      ["output_voltage", false],
      ["rail.dropout_voltage", false],
      ["rail.ratings.current", false],
      ["ratings.power", true],
      ["ratings.power.basis.sustained.tau", true],
      ["ratings.temperature.min", true],
      ["ratings.temperature.max", true],
    ]);
    expect(values[1]?.source).toEqual(guess);
  });

  it("marks each body's ratings when the model has no kind", () => {
    const values = modelValues({ red: { kind: "led", series_resistance: { value: 2, unit: "ohm", source: sheet }, ratings: { current: { value: 0.02, unit: "A", source: sheet } } } });
    expect(values.map((value) => [value.path, value.rated ?? false])).toEqual([
      ["red.series_resistance", false],
      ["red.ratings.current", true],
    ]);
  });

  it("reads no values from a part with no model", () => {
    expect(modelValues(undefined)).toEqual([]);
  });

  it("lists every estimate in every catalog part's model, so the page marks each", () => {
    let found = 0;
    for (const id of readdirSync(PARTS)) {
      const file = parseJsonc(readFileSync(join(PARTS, id, "part.jsonc"), "utf8")) as { model?: unknown };
      const listed = modelValues(file.model)
        .filter((value) => isEstimate(value.source))
        .map((value) => value.path);
      expect(listed, id).toEqual(estimates(file.model, "", []));
      for (const path of estimates(file, "", [])) {
        // A joint's travel and a value of a part inside this one sit on no card. A breadboard's
        // `holes.wiring` and a switch's bounce time sit on its card after the model's values, as partCards lists them.
        const after = path === "holes.wiring" || path === "facts.bounce_time";
        expect(/^(model|joints|parts)\./.test(path) || after, `${id} ${path}`).toBe(true);
      }
      found += listed.length;
    }
    expect(found).toBeGreaterThan(150);
  });
});

function part(name: string, uses: readonly string[], notes: readonly string[], file?: string): PartRecord {
  return {
    format: 1,
    type: "part",
    name,
    version: "0.1.0",
    title: `Part ${name}`,
    license: "MIT",
    registryDependencies: uses.map((id) => `${id}@0.1.0`),
    files: file === undefined ? [] : [{ path: "part.jsonc", url: `files/${name}`, sha256: name, bytes: file.length, license: "MIT" }],
    hash: "sha256:part",
    real: {},
    pins: [],
    params: [],
    ratings: [],
    notSimulated: notes.map((what) => ({ what, why: "Left out." })),
  };
}

describe("partCards", () => {
  it("reads the part file's values and lists each inner part's notes once, deepest included", () => {
    const board = '// a board\n{ "model": { "kind": "x", "r": { "value": 1, "unit": "ohm", "source": "user" }, }, }';
    const records = [
      part("board", ["chip", "module", "chip"], ["The board's own note"], board),
      part("module", ["chip", "crystal"], []),
      part("chip", [], ["The comparator", "Brown-out"]),
      part("crystal", [], ["Drift"]),
    ];
    const byName = new Map(records.map((record) => [record.name, record]));
    const catalog: Catalog = {
      name: "test",
      parts: records.map((record) => ({ record })),
      blocks: [],
      bytes: (sha256) => new TextEncoder().encode(sha256 === "board" ? board : ""),
      record: (name, version) => (version === "0.1.0" ? byName.get(name) : undefined),
    };
    const cards = partCards(catalog);
    expect(cards.board?.values).toEqual([{ path: "r", value: 1, unit: "ohm", source: "user" }]);
    expect(cards.board?.inner).toEqual([
      { id: "chip", title: "Part chip", notes: ["The comparator", "Brown-out"] },
      { id: "crystal", title: "Part crystal", notes: ["Drift"] },
    ]);
    expect(cards.chip).toEqual({ values: [], inner: [] });
  });

  it("lists a breadboard's wiring allowance per strip after its model values", () => {
    const board = '{ "holes": { "depth": 8, "wiring": { "value": 3.5e-12, "unit": "F", "source": "user" }, "strips": [] } }';
    const records = [part("board", [], [], board)];
    const catalog: Catalog = {
      name: "test",
      parts: records.map((record) => ({ record })),
      blocks: [],
      bytes: () => new TextEncoder().encode(board),
      record: () => undefined,
    };
    expect(partCards(catalog).board?.values).toEqual([{ path: "holes.wiring", value: 3.5e-12, unit: "F", source: "user" }]);
  });

  it("lists a switch's bounce time after its model values, and no other fact", () => {
    const button =
      '{ "params": { "bounce": { "unit": "s", "default": "2ms" } }, "model": { "kind": "switch", "bounce": null }, "facts": { "bounce_time": { "value": 2, "unit": "ms", "source": "user" }, "pretravel": { "value": 0.25, "unit": "mm", "source": "user" } } }';
    const catalog: Catalog = {
      name: "test",
      parts: [{ record: part("button", [], [], button) }],
      blocks: [],
      bytes: () => new TextEncoder().encode(button),
      record: () => undefined,
    };
    expect(partCards(catalog).button?.values).toEqual([{ path: "bounce_time", value: 2, unit: "ms", source: "user" }]);
  });

  it("lists the bounce time of the switch inside a module that its bounce setting reaches", () => {
    const files: Record<string, string> = {
      button: '{ "params": { "window": { "unit": "s", "default": "2ms" } }, "facts": { "bounce_time": { "value": 2, "unit": "ms", "source": "user" } } }',
      module: '{ "params": { "bounce": { "default": "2ms" } }, "parts": { "r1": { "type": "resistor" }, "sw": { "type": "button", "window": { "param": "bounce" } } } }',
      board: '{ "parts": { "sw": { "type": "button" } } }',
    };
    const records = [part("button", [], [], files.button), part("module", ["resistor", "button"], [], files.module), part("board", ["button"], [], files.board)];
    const catalog: Catalog = {
      name: "test",
      parts: records.map((record) => ({ record })),
      blocks: [],
      bytes: (sha256) => new TextEncoder().encode(files[sha256]),
      record: (name) => records.find((record) => record.name === name),
    };
    const cards = partCards(catalog);
    expect(cards.module?.values).toEqual([{ path: "bounce_time", value: 2, unit: "ms", source: "user" }]);
    expect(cards.board?.values).toEqual([]);
  });
});

describe("blockSpeeds", () => {
  const floors =
    "# a comment\nruler 0.13.0 0.5\nfast 2.4 2.5\nslow 0.045 0.051\n\nedge 0.9 1.000\nnear 0.9 0.996\nunder 0.9 0.994\nfloor 0.9 1.01\n";

  it("keeps the Blocks under real time with their card speed, not their floor", () => {
    expect(blockSpeeds(floors, ["fast", "slow", "edge", "near", "under", "floor", "gone", "ruler"])).toEqual({
      slow: 0.051,
      under: 0.994,
    });
  });

  it("fails on a line that is not a Block, its floor and its card speed", () => {
    expect(() => blockSpeeds("slow\n", ["slow"])).toThrow("bad speed floor line: slow");
    expect(() => blockSpeeds("slow 0.5\n", ["slow"])).toThrow("bad speed floor line: slow 0.5");
    expect(() => blockSpeeds("slow fast 0.5\n", ["slow"])).toThrow("bad speed floor line");
    expect(() => blockSpeeds("slow 0.5 fast\n", ["slow"])).toThrow("bad speed floor line");
    expect(() => blockSpeeds("slow 0.5 0.6 0.7\n", ["slow"])).toThrow("bad speed floor line");
  });

  it("reads the repo's floors, which name every Block under real time", () => {
    const text = readFileSync(resolve(PARTS, "../scripts/block-speed-floors"), "utf8");
    const blocks = readdirSync(resolve(PARTS, "../blocks"));
    const speeds = blockSpeeds(text, blocks);
    expect(speeds["nano-dc-motor-mosfet"]).toBeLessThan(1);
    expect(speeds["nano-led-fade"]).toBeUndefined();
  });
});
