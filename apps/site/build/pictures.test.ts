import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { BlockRecord, FileEntry, ItemRecord, PartRecord } from "../src/records.ts";
import type { Catalog } from "./catalog.ts";
import { blockPictureKey, parseJsonc, pictureFile, withoutProfile } from "./pictures.ts";

const sha = (text: string) => createHash("sha256").update(text).digest("hex");

/** A record's files from `path: contents`, and the bytes they hash to. */
function filesOf(contents: Record<string, string>, bytes: Map<string, Uint8Array>): FileEntry[] {
  return Object.entries(contents).map(([path, text]) => {
    const sha256 = sha(text);
    bytes.set(sha256, new TextEncoder().encode(text));
    return { path, url: `files/${sha256}`, sha256, bytes: text.length, license: "MIT" };
  });
}

const LED = `// A red LED.
{
  "format": 7,
  "part": "led-5mm",
  "version": "0.3.3",
  "title": "5 mm LED, red",
  "summary": "Round 5 mm through-hole LED.",
  "buy": [{ "seller": "DigiKey", "url": "https://example.com/led", "checked": "2026-11-08" },],
  "pins": { "anode": [1], "cathode": [2] },
  "uses": { "led-die": "0.1.0" },
  "model": { "kind": "led", "series_resistance": { "value": 2.115, "unit": "ohm" } },
  "view": { "glow": [{ "node": "body", "by": "brightness" }] }, /* drawn by current */
}
`;

const BLOCK = {
  "README.md": "# Button and LED\n",
  "block.jsonc": '{ "block": "demo", "version": "0.1.0" }',
  "scene.jsonc": '{ "parts": { "led": { "type": "led-5mm" } } }',
  "build/demo.ino.hex": ":00000001FF\n",
  "firmware/demo/demo.ino": "void setup() {}\n",
  "firmware/NOTICE": "The runtime.\n",
  "tests/demo.test": "expect led lit\n",
};

const PART = { "part.jsonc": LED, "led-5mm.glb": "glTF body", "LICENSE-model": "MIT\n" };

/** A catalog with Block `demo`, which runs `led-5mm`, each changed as the overrides say. */
function catalog(
  over: { block?: Partial<typeof BLOCK>; blockVersion?: string; part?: Partial<typeof PART>; partVersion?: string } = {},
): Catalog {
  const bytes = new Map<string, Uint8Array>();
  const partVersion = over.partVersion ?? "0.3.3";
  const part = {
    format: 1,
    type: "part",
    name: "led-5mm",
    version: partVersion,
    title: "5 mm LED",
    license: "MIT",
    registryDependencies: [],
    files: filesOf({ ...PART, ...over.part } as Record<string, string>, bytes),
    hash: "sha256:part",
  } as unknown as PartRecord;
  const files = filesOf({ ...BLOCK, ...over.block } as Record<string, string>, bytes);
  const block: BlockRecord = {
    format: 1,
    type: "block",
    name: "demo",
    version: over.blockVersion ?? "0.1.0",
    title: "Demo",
    license: "MIT",
    board: "nano-board",
    registryDependencies: [`led-5mm@${partVersion}`],
    files,
    hash: `sha256:${sha(files.map((file) => `${file.sha256}  ${file.path}\n`).join(""))}`,
  };
  const records = new Map<string, ItemRecord>([
    [`demo@${block.version}`, block],
    [`led-5mm@${part.version}`, part],
  ]);
  return {
    name: "test",
    parts: [{ record: part }],
    blocks: [{ record: block }],
    bytes: (sha256) => bytes.get(sha256) ?? new Uint8Array(),
    record: (name, version) => records.get(`${name}@${version}`),
  };
}

describe("blockPictureKey", () => {
  const base = blockPictureKey(catalog(), "demo");

  it("names the hash and the moment", () => {
    expect(base).toMatch(/^sha256:[0-9a-f]{64} at 1000 ms$/);
  });

  it("keeps the key when only the version, the README, block.jsonc, the tests or the sketch's sources change", () => {
    expect(blockPictureKey(catalog({ blockVersion: "0.1.1" }), "demo")).toBe(base);
    expect(blockPictureKey(catalog({ block: { "README.md": "# Shorter\n" } }), "demo")).toBe(base);
    expect(blockPictureKey(catalog({ block: { "block.jsonc": '{ "block": "demo", "version": "0.1.1" }' } }), "demo")).toBe(base);
    expect(blockPictureKey(catalog({ block: { "tests/demo.test": "expect led dark\n" } }), "demo")).toBe(base);
    expect(blockPictureKey(catalog({ block: { "firmware/demo/demo.ino": "// a comment\nvoid setup() {}\n" } }), "demo")).toBe(base);
  });

  it("changes the key when the scene or the firmware binary changes", () => {
    expect(blockPictureKey(catalog({ block: { "scene.jsonc": '{ "parts": { "led": { "type": "led-5mm", "at": [1, 0] } } }' } }), "demo")).not.toBe(base);
    expect(blockPictureKey(catalog({ block: { "build/demo.ino.hex": ":0100000000FF\n" } }), "demo")).not.toBe(base);
  });

  it("keeps the key when a part it runs changes only its text, its inner parts' versions, licence or comments", () => {
    const reworded = LED.replace("Round 5 mm through-hole LED.", "A round red LED.").replace('"0.3.3"', '"0.3.4"').replace("// A red LED.", "").replace('"0.1.0"', '"0.1.1"');
    expect(blockPictureKey(catalog({ partVersion: "0.3.4", part: { "part.jsonc": reworded } }), "demo")).toBe(base);
    expect(blockPictureKey(catalog({ part: { "LICENSE-model": "Apache-2.0\n" } }), "demo")).toBe(base);
  });

  it("changes the key when a part it runs changes its model or its simulation", () => {
    expect(blockPictureKey(catalog({ part: { "led-5mm.glb": "glTF other body" } }), "demo")).not.toBe(base);
    expect(blockPictureKey(catalog({ part: { "part.jsonc": LED.replace("2.115", "3.0") } }), "demo")).not.toBe(base);
  });
});

describe("withoutProfile", () => {
  it("leaves the pixels and drops the profile, once", () => {
    const chunks = (webp: Buffer) => {
      const found: string[] = [];
      for (let at = 12; at < webp.length; at += 8 + webp.readUInt32LE(at + 4) + (webp.readUInt32LE(at + 4) % 2)) found.push(webp.toString("latin1", at, at + 4));
      return found;
    };
    const drawn = readFileSync(pictureFile("led-5mm"));
    const out = withoutProfile(drawn);
    expect(chunks(out)).toEqual(chunks(drawn).filter((name) => name !== "ICCP"));
    expect(out.readUInt32LE(4)).toBe(out.length - 8);
    expect(out.subarray(-1000)).toEqual(drawn.subarray(-1000));
    expect(withoutProfile(out)).toEqual(out);
  });
});

describe("parseJsonc", () => {
  it("reads comments and trailing commas, and leaves them inside strings", () => {
    expect(parseJsonc('// x\n{ "a": "b // c, }", /* d */ "e": [1, 2,], }')).toEqual({ a: "b // c, }", e: [1, 2] });
    expect(parseJsonc('{ "a": "say \\"hi\\" /* no */" }')).toEqual({ a: 'say "hi" /* no */' });
  });
});
