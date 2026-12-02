import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import type { Catalog } from "../build/catalog.ts";
import { sitemapXml } from "../build/inputs.ts";
import {
  BLOCKS_DESCRIPTION,
  discoveryEntries,
  discoveryPaths,
  HOME_DESCRIPTION,
  llmsFullTxt,
  llmsTxt,
  ORIGIN,
  partsDescription,
} from "./llms.ts";
import type { BlockRecord, Item, PartRecord } from "./records.ts";

function blockItem(name: string, title: string, description?: string): Item<BlockRecord> {
  return {
    record: {
      format: 1,
      type: "block",
      name,
      version: "0.1.0",
      title,
      description,
      license: "MIT",
      board: "nano-board",
      registryDependencies: [],
      files: [],
      hash: "h",
    },
  };
}

function partItem(name: string, title: string, description?: string, listed?: boolean): Item<PartRecord> {
  return {
    listed,
    record: {
      format: 1,
      type: "part",
      name,
      version: "0.1.0",
      title,
      description,
      license: "MIT",
      registryDependencies: [],
      files: [],
      hash: "h",
      real: {},
      pins: [],
      params: [],
      ratings: [],
      notSimulated: [],
    },
  };
}

const FIXTURE_CATALOG: Catalog = {
  name: "@orbefab",
  blocks: [
    blockItem("uno-blink", "Uno\n  blink", "Blinks the\n  on-board LED."),
    blockItem("nano-button-led", "Nano [button] LED", "Press a button to light an LED."),
  ],
  parts: [
    partItem("resistor-220", "Resistor 220 ohm", "Through-hole resistor."),
    partItem("atmega328p", "ATmega328P", "MCU on the Nano.", false),
    partItem("led-5mm", "LED 5mm"),
  ],
  bytes: () => new Uint8Array(),
  record: () => undefined,
};

function extractLinks(markdown: string): string[] {
  return [...markdown.matchAll(/\[(?:\\\]|[^\]])*\]\(([^)]+)\)/g)].map((match) => match[1] ?? "");
}

function extractLocs(xml: string): string[] {
  return [...xml.matchAll(/<loc>([^<]+)<\/loc>/g)].map((match) => match[1] ?? "");
}

describe("discoveryPaths and llms output", () => {
  it("matches sitemap locs in order, includes unlisted parts, and excludes embed routes", () => {
    const paths = discoveryPaths(FIXTURE_CATALOG);
    const expectedPaths = [
      "/orbe/",
      "/orbe/blocks/",
      "/orbe/parts/",
      "/orbe/blocks/nano-button-led/",
      "/orbe/blocks/uno-blink/",
      "/orbe/parts/atmega328p/",
      "/orbe/parts/led-5mm/",
      "/orbe/parts/resistor-220/",
    ];
    expect(paths).toEqual(expectedPaths);

    const xml = sitemapXml(FIXTURE_CATALOG);
    const locs = extractLocs(xml);
    expect(locs).toEqual(paths.map((path) => `${ORIGIN}${path}`));

    const entries = discoveryEntries(FIXTURE_CATALOG);
    const txt = llmsTxt(entries);
    const full = llmsFullTxt(entries);

    expect(extractLinks(txt)).toEqual(locs);
    expect(txt).not.toContain("/embed/");
    expect(full).not.toContain("/embed/");
    expect(txt).not.toContain("## CLI");
    expect(full).not.toContain("## CLI");
    expect(txt).not.toContain("orbe skills get");
    expect(full).not.toContain("orbe skills get");

    expect(txt).toContain(partsDescription(2));
    expect(txt).toContain("- [Nano [button\\] LED](https://orbefab.com/orbe/blocks/nano-button-led/): Press a button to light an LED.");
    expect(txt).toContain("- [Uno blink](https://orbefab.com/orbe/blocks/uno-blink/): Blinks the on-board LED.");
    expect(txt).toContain("- [LED 5mm](https://orbefab.com/orbe/parts/led-5mm/)\n");
    expect(full).toContain("### Uno blink\n\nURL: https://orbefab.com/orbe/blocks/uno-blink/\n\nBlinks the on-board LED.");
    expect(full).toContain("### Get orbe\n\nURL: https://orbefab.com/orbe/\n\n" + HOME_DESCRIPTION);
  });
});

describe("route copy sync", () => {
  it("keeps index descriptions aligned with the route files", () => {
    const homeRoute = readFileSync(resolve(import.meta.dirname, "routes/index.tsx"), "utf8");
    const blocksRoute = readFileSync(resolve(import.meta.dirname, "routes/blocks/index.tsx"), "utf8");
    const partsRoute = readFileSync(resolve(import.meta.dirname, "routes/parts/index.tsx"), "utf8");

    expect(homeRoute).toContain(HOME_DESCRIPTION);
    expect(blocksRoute).toContain(BLOCKS_DESCRIPTION);
    expect(partsRoute.replace(/\$\{[^}]+\}/g, "42")).toContain(partsDescription(42));
  });
});
