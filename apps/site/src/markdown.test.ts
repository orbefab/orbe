import { INSTALL } from "@orbe/brand/message";
import { describe, expect, it } from "vitest";
import { blockMarkdown, partMarkdown } from "./markdown.ts";
import type { BlockRecord, PartRecord } from "./records.ts";

const common = { format: 1, version: "0.1.0", license: "MIT", registryDependencies: [], hash: "h" } as const;

const block: BlockRecord = {
  ...common,
  type: "block",
  name: "nano-button-led",
  title: "Button and LED on a Nano",
  description: "Press the button to light the LED.",
  board: "nano-board",
  files: [
    { path: "scene.jsonc", url: "", sha256: "a".repeat(64), bytes: 1, license: "MIT" },
    { path: "build/button.ino.hex", url: "", sha256: "b".repeat(64), bytes: 1, license: "MIT" },
  ],
};

const part: PartRecord = {
  ...common,
  type: "part",
  name: "led-5mm",
  title: "5 mm LED, red",
  files: [],
  real: {},
  pins: [{ name: "anode" }, { name: "cathode" }],
  params: [],
  ratings: [{ name: "current", value: 0.03, unit: "A" }],
  notSimulated: [{ what: "light", why: "The glow follows the current." }],
};

const facts = {
  record: block,
  scene: [{ ref: "led1", part: "led-5mm", press: false, values: [] }],
  wires: 6,
  title: () => "5 mm LED | red",
};

describe("a page in Markdown", () => {
  it("gives a Block's message, parts and files", () => {
    const text = blockMarkdown({ ...facts, install: true });
    expect(text).toContain("Start from the orbe Block nano-button-led.");
    expect(text).toContain(INSTALL);
    expect(text).toContain("Arduino Nano, 6 wires.");
    expect(text).toContain("| `led1` | [5 mm LED \\| red](https://orbefab.com/orbe/parts/led-5mm/) |");
    expect(text).toContain(`[scene.jsonc](https://orbefab.com/orbe/r/files/${"a".repeat(64)})`);
    expect(text).not.toContain("button.ino.hex");
  });

  it("gives a part's pins, ratings and what it leaves out", () => {
    const text = partMarkdown({ record: part, described: { params: [], ratings: [", continuous"] }, install: true });
    expect(text).toContain("`anode`, `cathode`");
    expect(text).toContain("- Current: 30 mA, continuous");
    expect(text).toContain("- light: The glow follows the current.");
    expect(text).toContain("`orbe add led-5mm`");
    expect(text).not.toContain("## Settings");
  });

  it("holds no install line in a build that shows none", () => {
    for (const text of [blockMarkdown({ ...facts, install: false }), partMarkdown({ record: part, described: { params: [], ratings: [""] }, install: false })]) {
      expect(text).not.toMatch(/orbe add|install\.sh|orbe part/);
    }
  });
});
