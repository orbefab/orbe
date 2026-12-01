import { at } from "./paths.ts";

export const ORIGIN = "https://orbefab.com";

export const HOME_DESCRIPTION =
  "orbe runs real firmware on simulated Arduino boards, so your agent can test a circuit before you build it.";

export const BLOCKS_DESCRIPTION =
  "Small circuits that work. Play each one live in your browser.";

export const partsDescription = (count: number) =>
  `The ${count} parts of the catalog, each with its pins, ratings, 3D model and files.`;

export const CLI_COMING =
  "The orbe CLI is coming. Its source and binaries are not public yet, so there is nothing to install today. Until then, browse the parts and play the Blocks here.";

// scripts/check-site.sh rejects site-owned files matching this pattern when ORBE_SITE_INSTALL is unset.
const BANNED_WITHOUT_INSTALL = /orbe add|cargo install|orbefab\.com\/orbe\/install\.sh/;

export interface DiscoveryCatalog {
  readonly blocks: readonly { readonly record: { readonly name: string } }[];
  readonly parts: readonly { readonly record: { readonly name: string } }[];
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

export interface SkillMeta {
  readonly name: string;
  readonly about: string;
  readonly path: string;
}

export interface SkillEntry {
  readonly name: string;
  readonly about: string;
  readonly text: string;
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

function assertNoInstallLines(text: string): string {
  const match = BANNED_WITHOUT_INSTALL.exec(text);
  if (match !== null) {
    throw new Error(`llms output matched "${match[0]}" while install is false`);
  }
  return text;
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

function skillBullet(skill: Pick<SkillEntry, "name" | "about">): string {
  const name = flatten(skill.name);
  const about = flatten(skill.about);
  return about === "" ? `- \`${name}\`` : `- \`${name}\`: ${about}`;
}

function cliIntro(install: boolean): string {
  if (!install) {
    return `${CLI_COMING} The guides below are what \`orbe skills get <name>\` prints once the CLI is installed. They are not pages on this site.`;
  }
  return `${ORIGIN}${at.home} shows how to install and run orbe. \`orbe skills get <name>\` prints one guide (they are not pages on this site), and \`orbe skills get core\` is the one to read first.`;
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

function fullSkillBlock(skill: SkillEntry): string {
  const parts = [`### \`${flatten(skill.name)}\``];
  const about = flatten(skill.about);
  if (about !== "") parts.push(about);
  const body = skill.text.trim();
  if (body !== "") parts.push(body);
  return parts.join("\n\n");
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

export function parseSkillsRs(source: string, filename: string): SkillMeta[] {
  const skillsArray = /pub\s+const\s+SKILLS\s*:\s*&\[Skill\]\s*=\s*&\[([\s\S]*?)\n\s*\];/.exec(source);
  if (skillsArray === null) {
    throw new Error(`could not find SKILLS in ${filename}`);
  }
  const body = skillsArray[1] ?? "";
  const expected = (body.match(/\bSkill\s*\{/g) ?? []).length;
  const pattern =
    /\bSkill\s*\{\s*name:\s*("(?:\\.|[^"\\])*")\s*,\s*about:\s*("(?:\\.|[^"\\])*")\s*,\s*text:\s*include_str!\(\s*("(?:\\.|[^"\\])*")\s*\)\s*,?\s*\}/g;
  const parsed: SkillMeta[] = [];
  for (const match of body.matchAll(pattern)) {
    parsed.push({
      name: JSON.parse(match[1] ?? '""') as string,
      about: JSON.parse(match[2] ?? '""') as string,
      path: JSON.parse(match[3] ?? '""') as string,
    });
  }
  if (parsed.length === 0 || parsed.length !== expected) {
    throw new Error(`parsed ${parsed.length} of ${expected} Skill blocks in ${filename}`);
  }
  return parsed;
}

export function llmsTxt(
  entries: readonly PageEntry[],
  skills: readonly SkillEntry[],
  install: boolean,
): string {
  const { site, blocks, parts } = partitionEntries(entries);
  const output = `${[
    "# Orbe",
    `> ${homeDescriptionOf(site)}`,
    section("Site", [site.map(pageBullet).join("\n")]),
    section("Blocks", [blocks.map(pageBullet).join("\n")]),
    section("Parts", [parts.map(pageBullet).join("\n")]),
    section("CLI", [cliIntro(install), skills.map(skillBullet).join("\n")]),
  ].join("\n\n")}\n`;
  return install ? output : assertNoInstallLines(output);
}

export function llmsFullTxt(
  entries: readonly PageEntry[],
  skills: readonly SkillEntry[],
  install: boolean,
): string {
  const { site, blocks, parts } = partitionEntries(entries);
  const cli = install
    ? section("CLI", [cliIntro(true), ...skills.map(fullSkillBlock)])
    : section("CLI", [cliIntro(false), skills.map(skillBullet).join("\n")]);
  const output = `${[
    "# Orbe",
    `> ${homeDescriptionOf(site)}`,
    section("Site", site.map(fullPageBlock)),
    section("Blocks", blocks.map(fullPageBlock)),
    section("Parts", parts.map(fullPageBlock)),
    cli,
  ].join("\n\n")}\n`;
  return install ? output : assertNoInstallLines(output);
}
