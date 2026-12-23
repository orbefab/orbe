import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import type { Catalog } from "../build/catalog.ts";
import { releaseLastmod, sitemapXml } from "../build/inputs.ts";
import {
  BLOCKS_DESCRIPTION,
  discoveryEntries,
  discoveryPaths,
  HOME_DESCRIPTION,
  LIMITS,
  llmsFullTxt,
  llmsTxt,
  ORIGIN,
  partsDescription,
  sitemapPaths,
  START_MESSAGE,
  WHAT_IT_CHECKS,
} from "./llms.ts";
import { at } from "./paths.ts";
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

function withTempRepo(run: (repo: string, git: (args: readonly string[], date?: string) => void) => void): void {
  const repo = mkdtempSync(join(tmpdir(), "orbe-lastmod-"));
  const git = (args: readonly string[], date?: string) => {
    const env: NodeJS.ProcessEnv = {
      ...process.env,
      GIT_CONFIG_NOSYSTEM: "1",
      GIT_CONFIG_GLOBAL: process.platform === "win32" ? "NUL" : "/dev/null",
      GIT_AUTHOR_NAME: "Test",
      GIT_AUTHOR_EMAIL: "test@example.com",
      GIT_COMMITTER_NAME: "Test",
      GIT_COMMITTER_EMAIL: "test@example.com",
    };
    if (date !== undefined) {
      env.GIT_AUTHOR_DATE = date;
      env.GIT_COMMITTER_DATE = date;
    }
    execFileSync("git", ["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", ...args], {
      cwd: repo,
      env,
      stdio: "pipe",
    });
  };
  try {
    git(["init", "-q", "-b", "main"]);
    run(repo, git);
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
}

function writeRepoFile(repo: string, rel: string, contents: string): void {
  const full = join(repo, rel);
  mkdirSync(dirname(full), { recursive: true });
  writeFileSync(full, contents);
}

describe("discoveryPaths, sitemapXml and llms output", () => {
  it("keeps unlisted parts in llms files, drops them from the sitemap, and excludes embed routes", () => {
    const paths = discoveryPaths(FIXTURE_CATALOG);
    const expectedDiscovery = [
      "/orbe/",
      "/orbe/blocks/",
      "/orbe/parts/",
      "/orbe/blocks/nano-button-led/",
      "/orbe/blocks/uno-blink/",
      "/orbe/parts/atmega328p/",
      "/orbe/parts/led-5mm/",
      "/orbe/parts/resistor-220/",
    ];
    expect(paths).toEqual(expectedDiscovery);

    const indexed = sitemapPaths(FIXTURE_CATALOG);
    const expectedSitemap = [
      "/orbe/",
      "/orbe/blocks/",
      "/orbe/parts/",
      "/orbe/blocks/nano-button-led/",
      "/orbe/blocks/uno-blink/",
      "/orbe/parts/led-5mm/",
      "/orbe/parts/resistor-220/",
    ];
    expect(indexed).toEqual(expectedSitemap);

    const xml = sitemapXml(FIXTURE_CATALOG);
    const locs = extractLocs(xml);
    expect(locs).toEqual(expectedSitemap.map((path) => `${ORIGIN}${path}`));
    expect(xml).not.toContain("/orbe/parts/atmega328p/");
    expect(xml).not.toContain("/embed/");
    expect(xml).not.toContain("<lastmod>");

    const dated = sitemapXml(FIXTURE_CATALOG, {
      "/orbe/": "2026-12-02",
      "/orbe/blocks/uno-blink/": "2026-11-22",
      "/orbe/parts/led-5mm/": "2026-12-01",
    });
    expect(dated).toContain("<loc>https://orbefab.com/orbe/</loc><lastmod>2026-12-02</lastmod>");
    expect(dated).toContain("<loc>https://orbefab.com/orbe/blocks/uno-blink/</loc><lastmod>2026-11-22</lastmod>");
    expect(dated).toContain("<loc>https://orbefab.com/orbe/parts/led-5mm/</loc><lastmod>2026-12-01</lastmod>");
    expect(dated).toContain("<loc>https://orbefab.com/orbe/parts/resistor-220/</loc></url>");

    const entries = discoveryEntries(FIXTURE_CATALOG);
    const txt = llmsTxt(entries, false);
    const full = llmsFullTxt(entries, false);

    expect(extractLinks(txt)).toEqual([`${ORIGIN}${at.parts}`, LIMITS.href, ...expectedDiscovery.map((path) => `${ORIGIN}${path}`)]);
    expect(txt).toContain("/orbe/parts/atmega328p/");
    expect(full).toContain("/orbe/parts/atmega328p/");
    expect(txt).not.toContain("/embed/");
    expect(full).not.toContain("/embed/");
    expect(txt).not.toContain("## CLI");
    expect(full).not.toContain("## CLI");
    expect(txt).not.toContain("orbe skills get");
    expect(full).not.toContain("orbe skills get");

    for (const text of [txt, full]) {
      expect(text).toContain(`\n\n${WHAT_IT_CHECKS} [Parts](${ORIGIN}${at.parts}) lists them all.\n\n[${LIMITS.title}](${LIMITS.href})\n\n`);
    }
    expect(txt).toContain(partsDescription(2));
    expect(txt).toContain("- [Nano [button\\] LED](https://orbefab.com/orbe/blocks/nano-button-led/): Press a button to light an LED.");
    expect(txt).toContain("- [Uno blink](https://orbefab.com/orbe/blocks/uno-blink/): Blinks the on-board LED.");
    expect(txt).toContain("- [LED 5mm](https://orbefab.com/orbe/parts/led-5mm/)\n");
    expect(full).toContain("### Uno blink\n\nURL: https://orbefab.com/orbe/blocks/uno-blink/\n\nBlinks the on-board LED.");
    expect(full).toContain("### Get orbe\n\nURL: https://orbefab.com/orbe/\n\n" + HOME_DESCRIPTION);
  });

  it("derives sitemap lastmod dates from release tags, dates a part no tag holds by the commit, and omits unlisted parts", () => {
    withTempRepo((repo, git) => {
      writeRepoFile(repo, "blocks/nano-button-led/block.jsonc", '{"version":"0.1.0"}\n');
      writeRepoFile(repo, "parts/led-5mm/part.jsonc", '{"version":"0.1.0"}\n');
      writeRepoFile(repo, "parts/resistor-220/part.jsonc", '{"version":"0.1.0"}\n');
      writeRepoFile(repo, "parts/led-0603/part.jsonc", '{"version":"0.1.0"}\n');
      git(["add", "."]);
      git(["commit", "-q", "-m", "v0.2.0"], "2026-05-10T12:00:00Z");
      git(["tag", "-a", "v0.2.0", "-m", "v0.2.0"], "2026-05-10T12:00:00Z");

      // Change only one directory before v0.2.1; its -06:00 timestamp rolls to 2026-06-02 in UTC.
      writeRepoFile(repo, "parts/led-5mm/part.jsonc", '{"version":"0.1.1"}\n');
      git(["add", "."]);
      git(["commit", "-q", "-m", "v0.2.1"], "2026-06-01T23:30:00-06:00");
      git(["tag", "-a", "v0.2.1", "-m", "v0.2.1"], "2026-06-01T23:30:00-06:00");

      // A part no tag holds yet ships in the next release, dated by the commit the site is built from.
      writeRepoFile(repo, "parts/bme280/part.jsonc", '{"version":"0.1.0"}\n');
      git(["add", "."]);
      git(["commit", "-q", "-m", "bme280"], "2026-06-20T10:00:00Z");

      const dates = releaseLastmod(repo, {
        blocks: [blockItem("nano-button-led", "Button and LED on a Nano")],
        parts: [
          partItem("led-5mm", "5 mm LED"),
          partItem("resistor-220", "Resistor 220 ohm"),
          partItem("led-0603", "0603 LED", undefined, false),
          partItem("bme280", "BME280"),
        ],
      });
      expect(dates).toEqual({
        "/orbe/": "2026-06-20",
        "/orbe/blocks/": "2026-05-10",
        "/orbe/parts/": "2026-06-20",
        "/orbe/blocks/nano-button-led/": "2026-05-10",
        "/orbe/parts/led-5mm/": "2026-06-02",
        "/orbe/parts/resistor-220/": "2026-05-10",
        "/orbe/parts/bme280/": "2026-06-20",
      });
      expect(dates["/orbe/parts/led-0603/"]).toBeUndefined();
    });
  });

  it("dates every sitemap page by the commit when a checkout has no tags", () => {
    withTempRepo((repo, git) => {
      writeRepoFile(repo, "blocks/uno-blink/block.jsonc", '{"version":"0.1.0"}\n');
      writeRepoFile(repo, "blocks/nano-button-led/block.jsonc", '{"version":"0.1.0"}\n');
      writeRepoFile(repo, "parts/resistor-220/part.jsonc", '{"version":"0.1.0"}\n');
      writeRepoFile(repo, "parts/atmega328p/part.jsonc", '{"version":"0.1.0"}\n');
      writeRepoFile(repo, "parts/led-5mm/part.jsonc", '{"version":"0.1.0"}\n');
      git(["add", "."]);
      git(["commit", "-q", "-m", "initial"], "2026-05-10T12:00:00Z");

      const dates = releaseLastmod(repo, FIXTURE_CATALOG);
      const xml = sitemapXml(FIXTURE_CATALOG, dates);
      const locs = [...xml.matchAll(/<loc>/g)];
      const lastmods = [...xml.matchAll(/<lastmod>2026-05-10<\/lastmod>/g)];
      expect(locs.length).toBeGreaterThan(0);
      expect(lastmods).toHaveLength(locs.length);
      expect(dates["/orbe/parts/atmega328p/"]).toBeUndefined();
    });
  });

  it("returns no lastmod dates outside a git checkout", () => {
    const dir = mkdtempSync(join(tmpdir(), "orbe-lastmod-"));
    try {
      expect(releaseLastmod(dir, FIXTURE_CATALOG)).toEqual({});
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("the message for an agent", () => {
  const fence = `\n\`\`\`text\n${START_MESSAGE}\n\`\`\`\n`;

  it("is in llms.txt and llms-full.txt when install lines show", () => {
    const entries = discoveryEntries(FIXTURE_CATALOG);
    expect(llmsTxt(entries, true)).toContain(fence);
    expect(llmsFullTxt(entries, true)).toContain(fence);
  });

  it("is the one README.md gives", () => {
    expect(readFileSync(resolve(import.meta.dirname, "../../../README.md"), "utf8")).toContain(fence);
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
