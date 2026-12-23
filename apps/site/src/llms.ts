import { at, ORIGIN } from "./paths.ts";

export { ORIGIN };

export const HOME_DESCRIPTION =
  "orbe runs your firmware on simulated Arduino and ESP32-S3 boards, so your agent can test a project's circuit and code before you buy parts or build it.";

/** What orbe checks, as Get orbe, llms.txt and README.md say it. A link to the parts follows. */
export const WHAT_IT_CHECKS =
  "orbe runs your firmware on simulated parts and checks the build against each part's datasheet. It checks the firmware, the wiring, the power and the parts' limits, and says what failed and why. It runs Arduino Nano and Uno boards, and ESP32-S3 boards and devices, with Wi-Fi on the ESP32-S3.";

export const INSTALL_COMMAND = "curl -fsSL https://orbefab.com/orbe/install.sh | sh";

/** What a person gives their agent, as Get orbe, llms.txt and README.md say it. */
export const START_MESSAGE = `I want to build <idea>.
Use orbe to design and test it before I buy parts.
If orbe is not installed, run: ${INSTALL_COMMAND}
Then run \`orbe skills get core\` and follow it.`;

export const LIMITS = { title: "What orbe does not simulate yet", href: "https://github.com/orbefab/orbe/blob/main/docs/limits.md" };

const CHECKS = `${WHAT_IT_CHECKS} [Parts](${ORIGIN}${at.parts}) lists them all.\n\n[${LIMITS.title}](${LIMITS.href})`;

const START = `## Start a project

Put your idea in place of \`<idea>\`, then give this message to your AI agent.

\`\`\`text
${START_MESSAGE}
\`\`\``;

export const BLOCKS_DESCRIPTION =
  "Small circuits that work. Play each one live in your browser.";

export const partsDescription = (count: number) =>
  `The ${count} parts of the catalog, each with its pins, ratings, 3D model and files.`;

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

function homeDescriptionOf(site: readonly PageEntry[]): string {
  const home = site.find((entry) => entry.path === at.home);
  return flatten(home?.description ?? HOME_DESCRIPTION);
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
    if (path === at.home) return { path, title: "Get orbe", description: HOME_DESCRIPTION };
    if (path === at.blocks) return { path, title: "Blocks", description: BLOCKS_DESCRIPTION };
    if (path === at.parts) return { path, title: "Parts", description: partsDescription(listedPartsCount) };
    const record = blocks.get(path) ?? parts.get(path);
    if (record === undefined) throw new Error(`missing catalog record for ${path}`);
    return { path, title: record.title, description: record.description };
  });
}

/** `install` is ORBE_SITE_INSTALL=1. Without it the message, which holds the install command, is
 * left out. */
export function llmsTxt(entries: readonly PageEntry[], install: boolean): string {
  const { site, blocks, parts } = partitionEntries(entries);
  return `${[
    "# Orbe",
    `> ${homeDescriptionOf(site)}`,
    CHECKS,
    ...(install ? [START] : []),
    section("Site", [site.map(pageBullet).join("\n")]),
    section("Blocks", [blocks.map(pageBullet).join("\n")]),
    section("Parts", [parts.map(pageBullet).join("\n")]),
  ].join("\n\n")}\n`;
}

export function llmsFullTxt(entries: readonly PageEntry[], install: boolean): string {
  const { site, blocks, parts } = partitionEntries(entries);
  return `${[
    "# Orbe",
    `> ${homeDescriptionOf(site)}`,
    CHECKS,
    ...(install ? [START] : []),
    section("Site", site.map(fullPageBlock)),
    section("Blocks", blocks.map(fullPageBlock)),
    section("Parts", parts.map(fullPageBlock)),
  ].join("\n\n")}\n`;
}
