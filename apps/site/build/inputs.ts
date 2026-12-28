// The Vite plugin that feeds the site what scripts/site.sh built from this commit: the registry
// in .scratch/site/registry, orbe-wasm in .scratch/site/wasm and the AVR runtime's source in
// .scratch/site/sources. It writes the public folder Vite serves and copies under /orbe/, and gives
// the server side the catalog as `virtual:orbe-site`.
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { compareVersions } from "@orbe/viewer/registry";
import type { Plugin } from "vite";
import { discoveryEntries, llmsFullTxt, llmsTxt, type SitemapCatalog, sitemapPaths } from "../src/llms.ts";
import { blockMarkdown, partMarkdown } from "../src/markdown.ts";
import { at, ORIGIN } from "../src/paths.ts";
import type { SiteData } from "../src/records.ts";
import { blockPack } from "./pack.ts";
import { blockScenes, blockSheets, blockSpeeds, type Catalog, partTexts, partViews, readCatalog, siteData } from "./catalog.ts";
import { blockPicture, linkPicture, listedBlocks, listedParts, pictureFile, readScenes, rowPicture, scenePicture, THEMES } from "./pictures.ts";

const REPO = resolve(import.meta.dirname, "../../..");
const INPUT = join(REPO, ".scratch/site");
/** The folder Vite serves at the base and copies into the build: the brand's public files, the
 * registry at r/, orbe-wasm at orbe-wasm/, each part's view.json, the runtime source and
 * apps/site/_headers. When install lines show, it also holds install.sh, served at /orbe/install.sh. */
export const PUBLIC = join(INPUT, "public");
const MODULE = "virtual:orbe-site";

function fail(message: string): never {
  throw new Error(`site: ${message}`);
}

function xmlText(text: string): string {
  return text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
}

function maxDate(dates: readonly (string | undefined)[]): string | undefined {
  let latest: string | undefined;
  for (const date of dates) {
    if (date !== undefined && (latest === undefined || date > latest)) latest = date;
  }
  return latest;
}

/** Last release-tag date (UTC YYYY-MM-DD) each published Block or listed part's directory tree
 * changed, across release tags v0.2.0 and later. A Block or part no tag holds yet ships in the next
 * release, so it takes the date of the commit the site is built from, and with no tags at all every
 * page does. Works in shallow checkouts; one that fetched no tags dates every page by the commit.
 * Outside a git checkout there are no dates. */
export function releaseLastmod(repo: string, catalog: SitemapCatalog): Record<string, string> {
  const git = (args: readonly string[]) => execFileSync("git", args, { cwd: repo, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  let tagLines: string[];
  let head: string;
  try {
    head = new Date(Number(git(["log", "-1", "--format=%ct", "HEAD"]).trim()) * 1000).toISOString().slice(0, 10);
    tagLines = git(["for-each-ref", "--format=%(refname:short) %(creatordate:unix)", "refs/tags/v*"])
      .trim()
      .split("\n")
      .filter(Boolean);
  } catch {
    return {};
  }
  const tags = tagLines
    .flatMap((line) => {
      const [tag, rawSec] = line.split(" ");
      const sec = Number(rawSec);
      if (tag === undefined || !/^v\d+\.\d+\.\d+$/.test(tag) || !Number.isFinite(sec)) return [];
      if (compareVersions(tag.slice(1), "0.2.0") < 0) return [];
      return [{ tag, date: new Date(sec * 1000).toISOString().slice(0, 10) }];
    })
    .sort((a, b) => compareVersions(a.tag.slice(1), b.tag.slice(1)));

  const seenOid = new Map<string, string>();
  const dirDates = new Map<string, string>();
  for (const { tag, date } of tags) {
    const lines = git(["ls-tree", tag, "parts/", "blocks/"]).trim().split("\n").filter(Boolean);
    for (const line of lines) {
      const [meta, dir] = line.split("\t");
      if (meta === undefined || dir === undefined) continue;
      const [, type, oid] = meta.split(" ");
      if (type !== "tree" || oid === undefined) continue;
      if (seenOid.get(dir) !== oid) {
        seenOid.set(dir, oid);
        dirDates.set(dir, date);
      }
    }
  }

  const lastmod: Record<string, string> = {};
  const blockDates: (string | undefined)[] = [];
  for (const { record } of catalog.blocks) {
    const date = dirDates.get(`blocks/${record.name}`) ?? head;
    if (date !== undefined) lastmod[at.block(record.name)] = date;
    blockDates.push(date);
  }
  const partDates: (string | undefined)[] = [];
  for (const item of catalog.parts) {
    if (item.listed === false) continue;
    const date = dirDates.get(`parts/${item.record.name}`) ?? head;
    if (date !== undefined) lastmod[at.part(item.record.name)] = date;
    partDates.push(date);
  }
  const blocksMax = maxDate(blockDates);
  const partsMax = maxDate(partDates);
  if (blocksMax !== undefined) lastmod[at.blocks] = blocksMax;
  if (partsMax !== undefined) lastmod[at.parts] = partsMax;
  const homeMax = maxDate([blocksMax, partsMax]);
  if (homeMax !== undefined) lastmod[at.home] = homeMax;
  return lastmod;
}

/** Absolute page URLs for https://orbefab.com/orbe/sitemap.xml. Embed routes and unlisted parts
 * stay out. */
export function sitemapXml(catalog: SitemapCatalog, lastmod?: Readonly<Record<string, string>>): string {
  const body = sitemapPaths(catalog)
    .map((path) => {
      const date = lastmod?.[path];
      const mod = date === undefined ? "" : `<lastmod>${xmlText(date)}</lastmod>`;
      return `  <url><loc>${xmlText(`${ORIGIN}${path}`)}</loc>${mod}</url>`;
    })
    .join("\n");
  return `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${body}\n</urlset>\n`;
}

async function assemble(install: boolean): Promise<SiteData> {
  const registry = join(INPUT, "registry");
  const wasm = join(INPUT, "wasm");
  const sources = join(INPUT, "sources");
  for (const need of [join(registry, "index.json"), join(wasm, "package.json"), sources]) {
    if (!existsSync(need)) fail(`${need} is missing. scripts/site.sh builds the registry, orbe-wasm and the sources first.`);
  }
  const engine = JSON.parse(readFileSync(join(wasm, "package.json"), "utf8")) as {
    version: string;
    files: string[];
    orbe?: { commit?: string | null };
  };
  const orbeWasm = (await import(pathToFileURL(join(wasm, "orbe_wasm.js")).href)) as {
    initSync(options: { module: Uint8Array }): void;
    Block: new () => { add(path: string, bytes: Uint8Array): void; builtInsNeeded(): string[] };
    giveBuiltIn(file: string, bytes: Uint8Array): void;
    partScene(id: string, block: unknown): string;
    Session: { open(name: string, block: unknown): { messages(): string[]; free(): void } };
    sceneParts(block: unknown): string;
    sheetParts(block: unknown): string;
    partText(record: string): string;
  };
  orbeWasm.initSync({ module: readFileSync(join(wasm, "orbe_wasm_bg.wasm")) });

  const catalog = readCatalog(registry);
  const open = (files: readonly (readonly [string, Uint8Array])[]) => {
    const block = new orbeWasm.Block();
    for (const [path, bytes] of files) block.add(path, bytes);
    return block;
  };
  const views = partViews(catalog, (id, files) => orbeWasm.partScene(id, open(files)));
  const scenes = blockScenes(catalog, (files) => orbeWasm.sceneParts(open(files)));
  const ready = (files: readonly (readonly [string, Uint8Array])[]) => {
    const block = open(files);
    for (const file of block.builtInsNeeded()) orbeWasm.giveBuiltIn(file, readFileSync(join(wasm, file)));
    return block;
  };
  const sheets = blockSheets(catalog, (files) => orbeWasm.sheetParts(ready(files)));
  const boards: Record<string, string> = {};
  const names = catalog.blocks.map(({ record }) => record.name);
  let next = 0;
  blockSheets(catalog, (files) => {
    const name = names[next++] as string;
    const session = orbeWasm.Session.open(name, ready(files));
    boards[name] = session.messages().find((text) => text.includes('"type":"scene"')) as string;
    session.free();
    return '{"parts":[],"jumpers":[]}';
  });
  const described = partTexts(catalog, (record) => orbeWasm.partText(record));

  rmSync(PUBLIC, { recursive: true, force: true });
  cpSync(join(REPO, "packages/brand/public"), PUBLIC, { recursive: true });
  cpSync(registry, join(PUBLIC, "r"), { recursive: true });
  for (const file of engine.files) cpSync(join(wasm, file), join(PUBLIC, "orbe-wasm", file));
  cpSync(sources, join(PUBLIC, "sources"), { recursive: true });
  const shown: Record<string, string> = {};
  for (const [id, view] of views) {
    mkdirSync(join(PUBLIC, "parts", id), { recursive: true });
    writeFileSync(join(PUBLIC, "parts", id, "view.json"), view.scene);
    if (view.shown !== undefined) shown[id] = view.shown;
  }
  // A listed part's or a Block's picture, drawn ahead of time by apps/site/scripts/pictures.ts.
  // One with none shows its card without one. The release draws the missing ones, and the Site
  // workflow's pictures check fails until every one has one.
  const pictures = {
    parts: listedParts(catalog).filter((id) => existsSync(pictureFile(id))),
    blocks: listedBlocks(catalog).filter((id) => existsSync(pictureFile(blockPicture(id)))),
    rows: listedBlocks(catalog).filter((id) => existsSync(pictureFile(rowPicture(id)))),
    links: listedBlocks(catalog).filter((id) => existsSync(pictureFile(linkPicture(id)))),
  };
  const drawn = readScenes();
  const scenePictures = Object.fromEntries(
    listedBlocks(catalog).flatMap((id) => {
      const board = drawn[id];
      return board !== undefined && THEMES.every((theme) => existsSync(pictureFile(scenePicture(id, theme)))) ? [[id, board] as const] : [];
    }),
  );
  for (const id of pictures.parts) cpSync(pictureFile(id), join(PUBLIC, "parts", id, "picture.webp"));
  for (const id of catalog.blocks.map(({ record }) => record.name)) mkdirSync(join(PUBLIC, "blocks", id), { recursive: true });
  for (const id of pictures.blocks) cpSync(pictureFile(blockPicture(id)), join(PUBLIC, "blocks", id, "picture.webp"));
  for (const id of pictures.rows) cpSync(pictureFile(rowPicture(id)), join(PUBLIC, "blocks", id, "small.webp"));
  for (const id of Object.keys(scenePictures)) for (const theme of THEMES) cpSync(pictureFile(scenePicture(id, theme)), join(PUBLIC, "blocks", id, `scene-${theme}.webp`));
  for (const id of pictures.links) cpSync(pictureFile(linkPicture(id)), join(PUBLIC, "blocks", id, "link.jpg"));
  const packs: Record<string, string> = {};
  mkdirSync(join(PUBLIC, "assets"), { recursive: true });
  for (const { record } of catalog.blocks) {
    const pack = blockPack(registry, record, boards[record.name] as string);
    writeFileSync(join(PUBLIC, pack.path), pack.bytes);
    packs[record.name] = at.asset(pack.path);
  }
  if (install) cpSync(join(REPO, "scripts/install.sh"), join(PUBLIC, "install.sh"));
  cpSync(join(REPO, "apps/site/_headers"), join(PUBLIC, "_headers"));
  writeFileSync(join(PUBLIC, "sitemap.xml"), sitemapXml(catalog, releaseLastmod(REPO, catalog)));
  const entries = discoveryEntries(catalog);
  writeFileSync(join(PUBLIC, "llms.txt"), llmsTxt(entries, install));
  writeFileSync(join(PUBLIC, "llms-full.txt"), llmsFullTxt(entries, install));

  const commit = engine.orbe?.commit ?? null;
  console.log(`site: ${catalog.parts.length} parts and ${catalog.blocks.length} Blocks from ${catalog.name}, sources ${readdirSync(sources).join(", ")}`);
  console.log(`site: install lines ${install ? "shown" : "hidden, the CLI is coming"}; orbe-wasm ${engine.version} from ${commit ?? "no commit"}`);
  if (commit === null || commit.endsWith("-dirty")) console.warn("site: warning: orbe-wasm was not built from a clean commit. Deploy a build of a clean checkout.");
  // A card shows the speed of a Block below real time from the floors file on this commit, which
  // CI measures, so no published record carries it.
  const floors = readFileSync(join(REPO, "scripts/block-speed-floors"), "utf8");
  const speeds = blockSpeeds(
    floors,
    catalog.blocks.map(({ record }) => record.name),
  );
  const site = siteData(catalog, { registry: catalog.name, engine: { version: engine.version, commit } }, shown, scenes, sheets, described, pictures, scenePictures, speeds, packs);
  const title = (id: string) => catalog.parts.find(({ record }) => record.name === id)?.record.title ?? id;
  for (const { record } of catalog.blocks) {
    const text = blockMarkdown({ record, sheet: sheets[record.name] ?? { parts: [], jumpers: [] }, wires: site.wireCounts[record.name] ?? 0, title, install });
    writeFileSync(join(PUBLIC, "blocks", record.name, "index.md"), text);
  }
  for (const { record } of catalog.parts) {
    const text = partMarkdown({ record, described: site.described[record.name] ?? { params: [], ratings: [] }, install });
    mkdirSync(join(PUBLIC, "parts", record.name), { recursive: true });
    writeFileSync(join(PUBLIC, "parts", record.name, "index.md"), text);
  }
  return site;
}

/** `install` is ORBE_SITE_INSTALL=1: install lines show. The footer links the repo either way. */
export function siteInputs(install: boolean): Plugin {
  let data: SiteData | null = null;
  return {
    name: "orbe-site-inputs",
    async config(_, env) {
      if (env.isPreview) return;
      // A build resolves this config once per environment, so it reads the inputs once and
      // shares them. A dev server reads them again on each restart.
      const once = globalThis as { orbeSiteInputs?: Promise<SiteData> };
      data = await (env.command === "build" ? (once.orbeSiteInputs ??= assemble(install)) : assemble(install));
      return { define: { __ORBE_SITE_INSTALL__: JSON.stringify(install) } };
    },
    resolveId: (id) => (id === MODULE ? `\0${MODULE}` : undefined),
    load(id) {
      if (id !== `\0${MODULE}`) return undefined;
      if (data === null) fail(`${MODULE} was imported before the inputs were read`);
      return `export default ${JSON.stringify(data)};`;
    },
  };
}
