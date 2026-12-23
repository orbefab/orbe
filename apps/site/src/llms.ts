import { LIMITS } from "@orbe/brand/links";
import { INSTALL_STEPS } from "@orbe/brand/message";
import { at, ORIGIN } from "./paths.ts";

export { ORIGIN };

/** What orbe is, in one sentence. */
export const WHAT_IT_IS =
  "orbe runs your firmware on simulated Arduino and ESP32-S3 boards, so your agent can test a project's circuit and code before you buy parts or build it.";

export const DOCS_DESCRIPTION =
  "How to install, update and remove orbe, the free Arduino and ESP32-S3 simulator for your AI agent. What to ask your agent, what orbe checks, and privacy.";

/** What orbe checks, as Docs, llms.txt and README.md say it. A link to the parts follows. */
export const WHAT_IT_CHECKS =
  "orbe runs your firmware on simulated parts and checks the build against each part's datasheet. It checks the firmware, the wiring, the power and the parts' limits, and says what failed and why. It runs Arduino Nano and Uno boards, and ESP32-S3 boards and devices, with Wi-Fi on the ESP32-S3.";

const CHECKS = `${WHAT_IT_CHECKS} [Parts](${ORIGIN}${at.parts}) lists them all.\n\n[${LIMITS.title}](${LIMITS.href})`;

export const BLOCKS_DESCRIPTION =
  "Small circuits that work. Play one in your browser, then make it yours.";

export const partsDescription = (count: number) =>
  `The ${count} parts of the catalog, each with its pins, ratings, 3D model and files.`;

/** Over the Blocks in llms.txt. A Block's page and a part's page each have one. */
const EACH_IN_MARKDOWN = "Each Block's page and each part's page is also there in Markdown, at `index.md` under its address.";

export interface DiscoveryCatalog {
  readonly blocks: readonly { readonly record: { readonly name: string } }[];
  readonly parts: readonly { readonly record: { readonly name: string } }[];
}

export interface SitemapCatalog {
  readonly blocks: readonly { readonly record: { readonly name: string } }[];
  readonly parts: readonly { readonly listed?: boolean; readonly record: { readonly name: string } }[];
}

export interface PageCatalog {
  readonly blocks: readonly {
    readonly record: { readonly name: string; readonly title: string; readonly description?: string };
  }[];
  readonly parts: readonly {
    readonly listed?: boolean;
    readonly record: { readonly name: string; readonly title: string; readonly description?: string };
  }[];
}

export interface PageEntry {
  readonly path: string;
  readonly title: string;
  readonly description?: string;
}

function flatten(text: string | undefined): string {
  return (text ?? "").replace(/\s+/g, " ").trim();
}

function escapeLinkText(text: string): string {
  return flatten(text).replaceAll("]", "\\]");
}

function absoluteUrl(path: string): string {
  return path.startsWith("https://") || path.startsWith("http://") ? path : `${ORIGIN}${path}`;
}

function partitionEntries(entries: readonly PageEntry[]) {
  const site: PageEntry[] = [];
  const blocks: PageEntry[] = [];
  const parts: PageEntry[] = [];
  for (const entry of entries) {
    if (entry.path === at.home || entry.path === at.blocks || entry.path === at.parts) {
      site.push(entry);
    } else if (entry.path.startsWith(at.blocks)) {
      blocks.push(entry);
    } else if (entry.path.startsWith(at.parts)) {
      parts.push(entry);
    } else {
      site.push(entry);
    }
  }
  return { site, blocks, parts };
}

function pageBullet(entry: PageEntry): string {
  const title = escapeLinkText(entry.title);
  const url = absoluteUrl(entry.path);
  const description = flatten(entry.description);
  return description === "" ? `- [${title}](${url})` : `- [${title}](${url}): ${description}`;
}

function section(heading: string, parts: readonly string[]): string {
  const nonEmpty = parts.filter((part) => part !== "");
  return nonEmpty.length === 0 ? `## ${heading}` : `## ${heading}\n\n${nonEmpty.join("\n\n")}`;
}

function fullPageBlock(entry: PageEntry): string {
  const lines = [`### ${flatten(entry.title)}`, "", `URL: ${absoluteUrl(entry.path)}`];
  const description = flatten(entry.description);
  if (description !== "") lines.push("", description);
  return lines.join("\n");
}

export function discoveryPaths(catalog: DiscoveryCatalog): string[] {
  return [
    at.home,
    at.blocks,
    at.parts,
    ...catalog.blocks.map((item) => item.record.name).sort().map(at.block),
    ...catalog.parts.map((item) => item.record.name).sort().map(at.part),
  ];
}

/** Page paths for sitemap.xml: hubs, Blocks and listed parts. Unlisted sub-parts stay out. */
export function sitemapPaths(catalog: SitemapCatalog): string[] {
  return [
    at.home,
    at.blocks,
    at.parts,
    ...catalog.blocks.map((item) => item.record.name).sort().map(at.block),
    ...catalog.parts
      .filter((item) => item.listed !== false)
      .map((item) => item.record.name)
      .sort()
      .map(at.part),
  ];
}

export function discoveryEntries(catalog: PageCatalog): PageEntry[] {
  const blocks = new Map(catalog.blocks.map((item) => [at.block(item.record.name), item.record]));
  const parts = new Map(catalog.parts.map((item) => [at.part(item.record.name), item.record]));
  const listedPartsCount = catalog.parts.filter((item) => item.listed !== false).length;

  return discoveryPaths(catalog).map((path) => {
    if (path === at.home) return { path, title: "Docs", description: DOCS_DESCRIPTION };
    if (path === at.blocks) return { path, title: "Blocks", description: BLOCKS_DESCRIPTION };
    if (path === at.parts) return { path, title: "Parts", description: partsDescription(listedPartsCount) };
    const record = blocks.get(path) ?? parts.get(path);
    if (record === undefined) throw new Error(`missing catalog record for ${path}`);
    return { path, title: record.title, description: record.description };
  });
}

/** The parts of a list with those left out that a build does not show. */
const shown = (sections: readonly (string | undefined)[]) => sections.filter((section) => section !== undefined);

/** `install` says whether the build shows install lines. */
export function llmsTxt(entries: readonly PageEntry[], install: boolean): string {
  const { site, blocks, parts } = partitionEntries(entries);
  return `${shown([
    "# Orbe",
    `> ${WHAT_IT_IS}`,
    install ? section("Install", [INSTALL_STEPS]) : undefined,
    CHECKS,
    section("Site", [site.map(pageBullet).join("\n")]),
    section("Blocks", [EACH_IN_MARKDOWN, blocks.map(pageBullet).join("\n")]),
    section("Parts", [parts.map(pageBullet).join("\n")]),
  ]).join("\n\n")}\n`;
}

export function llmsFullTxt(entries: readonly PageEntry[], install: boolean): string {
  const { site, blocks, parts } = partitionEntries(entries);
  return `${shown([
    "# Orbe",
    `> ${WHAT_IT_IS}`,
    install ? section("Install", [INSTALL_STEPS]) : undefined,
    CHECKS,
    section("Site", site.map(fullPageBlock)),
    section("Blocks", blocks.map(fullPageBlock)),
    section("Parts", parts.map(fullPageBlock)),
  ]).join("\n\n")}\n`;
}
