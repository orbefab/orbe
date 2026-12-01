import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import type { Catalog } from "../build/catalog.ts";
import { sitemapXml } from "../build/inputs.ts";
import {
  BLOCKS_DESCRIPTION,
  CLI_COMING,
  discoveryEntries,
  discoveryPaths,
  HOME_DESCRIPTION,
  llmsFullTxt,
  llmsTxt,
  ORIGIN,
  parseSkillsRs,
  partsDescription,
  type SkillEntry,
} from "./llms.ts";
import type { BlockRecord, Item, PartRecord } from "./records.ts";

const BANNED = /orbe add|cargo install|orbefab\.com\/orbe\/install\.sh/;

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
};

const FIXTURE_SKILLS: readonly SkillEntry[] = [
  {
    name: "core",
    about: "Read first: the rules and the loop.",
    text: "# orbe\n\nRun `orbe add led-5mm` to add a part.\n",
  },
  {
    name: "arduino",
    about: "Load when building Nano or Uno firmware.",
    text: "# orbe: arduino\n\nBuild with arduino-cli.\n",
  },
];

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
    const txt = llmsTxt(entries, FIXTURE_SKILLS, false);
    const full = llmsFullTxt(entries, FIXTURE_SKILLS, false);

    expect(extractLinks(txt)).toEqual(locs);
    expect(txt).not.toContain("/embed/");
    expect(full).not.toContain("/embed/");

    expect(txt).toContain(partsDescription(2));
    expect(txt).toContain("- [Nano [button\\] LED](https://orbefab.com/orbe/blocks/nano-button-led/): Press a button to light an LED.");
    expect(txt).toContain("- [Uno blink](https://orbefab.com/orbe/blocks/uno-blink/): Blinks the on-board LED.");
    expect(txt).toContain("- [LED 5mm](https://orbefab.com/orbe/parts/led-5mm/)\n");
  });

  it("omits install commands when install is false and includes skill markdown when install is true", () => {
    const entries = discoveryEntries(FIXTURE_CATALOG);

    const offTxt = llmsTxt(entries, FIXTURE_SKILLS, false);
    const offFull = llmsFullTxt(entries, FIXTURE_SKILLS, false);
    for (const output of [offTxt, offFull]) {
      expect(output).toContain(CLI_COMING);
      for (const skill of FIXTURE_SKILLS) {
        expect(output).toContain(skill.about);
      }
      expect(output).not.toMatch(BANNED);
      expect(output).not.toContain("Build with arduino-cli.");
    }

    const onTxt = llmsTxt(entries, FIXTURE_SKILLS, true);
    const onFull = llmsFullTxt(entries, FIXTURE_SKILLS, true);
    for (const output of [onTxt, onFull]) {
      expect(output).not.toContain(CLI_COMING);
      expect(output).toContain("https://orbefab.com/orbe/");
      expect(output).toContain("`orbe skills get <name>`");
      expect(output).toContain("`orbe skills get core`");
    }
    expect(onFull).toContain("orbe add led-5mm");
    expect(onFull).toContain("# orbe: arduino");
    expect(onFull).toContain("Build with arduino-cli.");
  });

  it("throws when install is false and output matches a banned install pattern", () => {
    const entries = discoveryEntries(FIXTURE_CATALOG);
    for (const bad of ["Run orbe add led-5mm", "Run cargo install orbe", "Fetch orbefab.com/orbe/install.sh"]) {
      const skills: SkillEntry[] = [{ name: "bad", about: bad, text: "# bad\n" }];
      expect(() => llmsTxt(entries, skills, false)).toThrow();
      expect(() => llmsFullTxt(entries, skills, false)).toThrow();
    }
  });
});

describe("parseSkillsRs", () => {
  it("parses every Skill block in apps/orbe/src/skills.rs and generates safe install-false output", () => {
    const skillsFile = resolve(import.meta.dirname, "../../orbe/src/skills.rs");
    const source = readFileSync(skillsFile, "utf8");
    const skillsDir = dirname(skillsFile);

    const parsed = parseSkillsRs(source, skillsFile);
    const blockCount = (source.match(/^\s*Skill\s*\{/gm) ?? []).length;
    expect(parsed.length).toBe(blockCount);
    expect(parsed.length).toBeGreaterThan(0);

    const names = new Set(parsed.map((skill) => skill.name));
    expect(names.size).toBe(parsed.length);

    const loaded: SkillEntry[] = parsed.map((skill) => {
      expect(skill.about.trim().length).toBeGreaterThan(0);
      const text = readFileSync(resolve(skillsDir, skill.path), "utf8");
      expect(text.startsWith("# ")).toBe(true);
      return { name: skill.name, about: skill.about, text };
    });

    const entries = discoveryEntries(FIXTURE_CATALOG);
    const offTxt = llmsTxt(entries, loaded, false);
    const offFull = llmsFullTxt(entries, loaded, false);
    expect(offTxt).not.toMatch(BANNED);
    expect(offFull).not.toMatch(BANNED);
  });

  it("throws and names the file when a Skill block cannot be parsed", () => {
    const broken = `pub const SKILLS: &[Skill] = &[\n    Skill {\n        name: "core",\n        about: "desc",\n    },\n];\n`;
    expect(() => parseSkillsRs(broken, "apps/orbe/src/skills.rs")).toThrow("apps/orbe/src/skills.rs");
  });
});

describe("route copy sync", () => {
  it("keeps index descriptions and CLI coming copy aligned with route and layout files", () => {
    const homeRoute = readFileSync(resolve(import.meta.dirname, "routes/index.tsx"), "utf8");
    const blocksRoute = readFileSync(resolve(import.meta.dirname, "routes/blocks/index.tsx"), "utf8");
    const partsRoute = readFileSync(resolve(import.meta.dirname, "routes/parts/index.tsx"), "utf8");
    const layout = readFileSync(resolve(import.meta.dirname, "pages/layout.tsx"), "utf8").replace(/\s+/g, " ");

    expect(homeRoute).toContain(HOME_DESCRIPTION);
    expect(blocksRoute).toContain(BLOCKS_DESCRIPTION);
    expect(partsRoute.replace(/\$\{[^}]+\}/g, "42")).toContain(partsDescription(42));
    expect(layout).toContain(CLI_COMING);
  });
});
