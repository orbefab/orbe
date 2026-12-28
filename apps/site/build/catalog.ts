// Reads the registry `orbe-registry`'s tool wrote into what the pages render from, and draws each
// part's scene with orbe-wasm's `partScene`. Runs in Node, at build time only.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { compareVersions } from "@orbe/viewer/registry";
import { at } from "../src/paths.ts";
import { BELOW_REAL_TIME, si } from "../src/format.ts";
import { parseJsonc } from "./pictures.ts";
import {
  type BlockRecord,
  dependencyId,
  type IndexRow,
  type InnerNotes,
  type Item,
  type ItemRecord,
  type PartCard,
  type PartRecord,
  type PartText,
  type PartValue,
  type ScenePart,
  type Sheet,
  type Site,
  type SiteData,
} from "../src/records.ts";

export interface Catalog {
  readonly name: string;
  readonly parts: readonly Item<PartRecord>[];
  readonly blocks: readonly Item<BlockRecord>[];
  /** Each file's bytes, by SHA-256, from the registry's `files/`. */
  readonly bytes: (sha256: string) => Uint8Array;
  /** The record of `name` at `version`, any version the index lists, or undefined. */
  readonly record: (name: string, version: string) => ItemRecord | undefined;
}

/** The catalog in a registry folder `orbe-registry`'s tool wrote. */
export function readCatalog(dir: string): Catalog {
  const read = (path: string) => JSON.parse(readFileSync(join(dir, path), "utf8")) as unknown;
  const index = read("index.json") as { format: number; name: string; items: readonly IndexRow[] };
  if (index.format !== 1) throw new Error(`${dir}/index.json is format ${index.format}, and the site reads 1`);
  const rows = new Map<string, IndexRow[]>();
  for (const row of index.items) rows.set(row.name, [...(rows.get(row.name) ?? []), row]);
  const newest = [...rows.values()].map((list) => {
    const sorted = [...list].sort((a, b) => compareVersions(a.version, b.version));
    const last = sorted[sorted.length - 1] as IndexRow;
    return {
      record: read(last.url) as ItemRecord,
      listed: last.listed !== false,
    };
  });
  const parts: Item<PartRecord>[] = [];
  const blocks: Item<BlockRecord>[] = [];
  for (const { record, listed } of newest) {
    if (record.type === "part") parts.push({ record, listed });
    else blocks.push({ record, listed });
  }
  const urls = new Map(index.items.map((row) => [`${row.name}@${row.version}`, row.url]));
  const record = (name: string, version: string) => {
    const url = urls.get(`${name}@${version}`);
    return url === undefined ? undefined : (read(url) as ItemRecord);
  };
  return { name: index.name, parts, blocks, bytes: (sha256) => readFileSync(join(dir, "files", sha256)), record };
}

/** A Block file a page can show as text: the scene, the tests, the firmware's sources and the
 * README. */
export const isText = (path: string) =>
  path === "scene.jsonc" || path === "README.md" || path.startsWith("tests/") || /^firmware\/.+\.(ino|c|cpp|h)$/.test(path);

/** Each Block of `blocks` whose card speed in `floors`, the text of scripts/block-speed-floors, is
 * under real time, with that speed. A speed from 0.995 up reads as `1.00x`, so it is real time. A
 * card speed is a Block's session speed as the slowest CI runner measured it, so a card shows it as
 * the Block's speed. The floor beside it, which CI holds the Block to, can be lower than any runner
 * measured, so a card does not show it. The `ruler` line, which CI scales each speed by, is
 * skipped. Any other line that is not `<block> <floor> <card speed>` fails the build. A Block with
 * no line, such as one the published catalog keeps after it left the repo, shows none. */
export function blockSpeeds(floors: string, blocks: readonly string[]): Record<string, number> {
  const all = new Map<string, number>();
  for (const raw of floors.split("\n")) {
    const line = raw.trim();
    if (line === "" || line.startsWith("#")) continue;
    const [name, floorText, speedText, ...rest] = line.split(/\s+/);
    if (name === "ruler") continue;
    const floor = Number(floorText);
    const speed = Number(speedText);
    if (name === undefined || rest.length > 0 || !(floor > 0) || !(speed > 0)) throw new Error(`site: bad speed floor line: ${line}`);
    all.set(name, speed);
  }
  const speeds: Record<string, number> = {};
  for (const name of blocks) {
    const speed = all.get(name);
    if (speed !== undefined && speed < BELOW_REAL_TIME) speeds[name] = speed;
  }
  return speeds;
}

export function siteData(
  catalog: Catalog,
  site: Site,
  shown: Readonly<Record<string, string>>,
  scenes: Readonly<Record<string, readonly ScenePart[]>>,
  sheets: Readonly<Record<string, Sheet>>,
  described: Readonly<Record<string, PartText>>,
  pictures: SiteData["pictures"] = { parts: [], blocks: [], rows: [], links: [] },
  scenePictures: SiteData["scenePictures"] = {},
  speeds: SiteData["speeds"] = {},
  packs: SiteData["packs"] = {},
): SiteData {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const texts: Record<string, string> = {};
  for (const { record } of catalog.blocks) {
    for (const file of record.files) if (isText(file.path)) texts[file.sha256] = decoder.decode(catalog.bytes(file.sha256));
  }
  return { site, parts: catalog.parts, blocks: catalog.blocks, texts, scenes, sheets, shown, described, cards: partCards(catalog), pictures, scenePictures, speeds, packs, wireCounts: wireCounts(catalog) };
}

/** How many wires each Block's scene lists, which are the ones a person puts in. */
function wireCounts(catalog: Catalog): Record<string, number> {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const counts: Record<string, number> = {};
  for (const { record } of catalog.blocks) {
    const file = record.files.find((entry) => entry.path === "scene.jsonc");
    if (file === undefined) throw new Error(`${record.name} has no scene.jsonc`);
    const scene = parseJsonc(decoder.decode(catalog.bytes(file.sha256))) as { wires?: readonly unknown[] };
    counts[record.name] = scene.wires?.length ?? 0;
  }
  return counts;
}

/** Each `{ value, unit }` in a part file's `model`, in file order. A value under `ratings` the
 * record lists, the model's own or each body's when the model has no `kind`, is marked `rated`. */
export function modelValues(model: unknown): PartValue[] {
  const values: PartValue[] = [];
  const kinded = typeof model === "object" && model !== null && "kind" in model;
  const walk = (node: unknown, path: string) => {
    if (Array.isArray(node)) {
      node.forEach((child, index) => walk(child, `${path}[${index}]`));
      return;
    }
    if (typeof node !== "object" || node === null) return;
    const written = node as { value?: unknown; unit?: unknown; source?: PartValue["source"] };
    if (typeof written.value === "number" && typeof written.unit === "string") {
      const at = path.split(".").indexOf("ratings");
      const rated = at === 0 || (at === 1 && !kinded);
      values.push({ path, value: written.value, unit: written.unit, source: written.source, ...(rated ? { rated: true } : {}) });
    }
    for (const [key, child] of Object.entries(node)) {
      if (key !== "value" && key !== "unit" && key !== "source") walk(child, path === "" ? key : `${path}.${key}`);
    }
  };
  walk(model, "");
  return values;
}

/** What a card reads of a `part.jsonc`. */
interface PartFile {
  readonly model?: unknown;
  readonly holes?: unknown;
  readonly facts?: { readonly bounce_time?: unknown };
  readonly params?: Readonly<Record<string, unknown>>;
  readonly parts?: Readonly<Record<string, Readonly<Record<string, unknown>>>>;
}

/** Each part's model values and the notes of each part inside it, by part id. */
export function partCards(catalog: Catalog): Record<string, PartCard> {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const cards: Record<string, PartCard> = {};
  const read = (record: ItemRecord): PartFile => {
    const file = record.files.find((entry) => entry.path === "part.jsonc");
    return file === undefined ? {} : (parseJsonc(decoder.decode(catalog.bytes(file.sha256))) as PartFile);
  };
  // The bounce time the default of the part's param `name` rests on: its own `bounce_time` fact,
  // or the one of the switch inside it that takes the param, as `orbe part` finds it.
  const bounceTime = (record: ItemRecord, name: string): readonly PartValue[] => {
    const part = read(record);
    if (part.params?.[name] === undefined) return [];
    if (part.facts?.bounce_time !== undefined) return modelValues({ bounce_time: part.facts.bounce_time });
    for (const { type, ...given } of Object.values(part.parts ?? {})) {
      const taken = Object.entries(given).find(([, value]) => (value as { param?: unknown } | null)?.param === name);
      if (taken === undefined) continue;
      const dependency = record.registryDependencies.find((each) => dependencyId(each) === type);
      const child = dependency === undefined ? undefined : catalog.record(dependencyId(dependency), dependency.slice(dependencyId(dependency).length + 1));
      return child === undefined ? [] : bounceTime(child, taken[0]);
    }
    return [];
  };
  for (const { record } of catalog.parts) {
    const part = read(record);
    const inner: InnerNotes[] = [];
    const seen = new Set([record.name]);
    const visit = (dependencies: readonly string[]) => {
      for (const dependency of dependencies) {
        const id = dependencyId(dependency);
        if (seen.has(id)) continue;
        seen.add(id);
        const child = catalog.record(id, dependency.slice(id.length + 1));
        if (child?.type !== "part") continue;
        if (child.notSimulated.length > 0) inner.push({ id, title: child.title, notes: child.notSimulated.map((note) => note.what) });
        visit(child.registryDependencies);
      }
    };
    visit(record.registryDependencies);
    const wiring = modelValues({ holes: part.holes }).filter((value) => value.path === "holes.wiring");
    const bounce = bounceTime(record, "bounce");
    cards[record.name] = { values: [...modelValues(part.model), ...wiring, ...bounce], inner };
  }
  return cards;
}

/** What `orbe part` prints for a part's params and ratings: orbe-wasm's `partText` on the
 * record's JSON text. */
export type DescribePart = (record: string) => string;

/** Each part's params and ratings in the words `orbe part` prints, by part id. */
export function partTexts(catalog: Catalog, describe: DescribePart): Record<string, PartText> {
  const texts: Record<string, PartText> = {};
  for (const { record } of catalog.parts) texts[record.name] = JSON.parse(describe(JSON.stringify(record))) as PartText;
  return texts;
}

/** Reads one Block's placed parts. `files` is `[path, bytes]`: the Block's own files, and every
 * catalog part's `part.jsonc` at `parts/<id>/part.jsonc`. */
export type ReadScene = (files: readonly (readonly [string, Uint8Array])[]) => string;

/** Each Block's placed parts, from the scene reader. A finding fails the build. */
export function blockScenes(catalog: Catalog, read: ReadScene): Record<string, ScenePart[]> {
  const partFiles: [string, Uint8Array][] = [];
  for (const { record } of catalog.parts) {
    const file = record.files.find((entry) => entry.path === "part.jsonc");
    if (file !== undefined) partFiles.push([`parts/${record.name}/part.jsonc`, catalog.bytes(file.sha256)]);
  }
  const scenes: Record<string, ScenePart[]> = {};
  for (const { record } of catalog.blocks) {
    const files: [string, Uint8Array][] = [...partFiles];
    for (const file of record.files) files.push([file.path, catalog.bytes(file.sha256)]);
    try {
      scenes[record.name] = JSON.parse(read(files)) as ScenePart[];
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      throw new Error(`${record.name}: ${message}`);
    }
  }
  return scenes;
}

/** Reads what one Block takes to build: orbe-wasm's `sheetParts` on the Block's own files and every file
 * of the parts it uses, at the versions it names, each part's at `parts/<id>/<path>`. */
export type ReadSheet = (files: readonly (readonly [string, Uint8Array])[], name: string) => string;

/** What each Block takes to build, as `orbe sheet` lists it. A finding fails the build. */
export function blockSheets(catalog: Catalog, read: ReadSheet): Record<string, Sheet> {
  return readBlocks(catalog, (files, name) => JSON.parse(read(files, name)) as Sheet);
}

/** The scene message each Block's session sends first, as its text, from the engine the page runs. A
 * Block that does not open fails the build. */
export function blockStarts(catalog: Catalog, read: ReadSheet): Record<string, string> {
  return readBlocks(catalog, (files, name) => {
    const text = read(files, name);
    if ((JSON.parse(text) as { type?: unknown }).type !== "scene") throw new Error("its session sends no scene first");
    return text;
  });
}

/** What `read` gives for each Block's own files and every file of the parts it uses. */
function readBlocks<T>(catalog: Catalog, read: (files: readonly (readonly [string, Uint8Array])[], name: string) => T): Record<string, T> {
  const found: Record<string, T> = {};
  for (const { record } of catalog.blocks) {
    const files = record.files.map((file): [string, Uint8Array] => [file.path, catalog.bytes(file.sha256)]);
    const seen = new Set<string>();
    const add = (dependencies: readonly string[]) => {
      for (const dependency of dependencies) {
        if (seen.has(dependency)) continue;
        seen.add(dependency);
        const id = dependencyId(dependency);
        const part = catalog.record(id, dependency.slice(id.length + 1));
        if (part === undefined) throw new Error(`${record.name} uses ${dependency}, which the index does not list`);
        for (const file of part.files) files.push([`parts/${id}/${file.path}`, catalog.bytes(file.sha256)]);
        add(part.registryDependencies);
      }
    };
    add(record.registryDependencies);
    try {
      found[record.name] = read(files, record.name);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      throw new Error(`${record.name}: ${message}`);
    }
  }
  return found;
}

/** Draws one part on its own: orbe-wasm's `partScene` on the part's files and those of every
 * part it is built from, each as `[parts/<id>/<path>, bytes]`. */
export type DrawPart = (id: string, files: readonly (readonly [string, Uint8Array])[]) => string;

interface DrawnScene {
  instances: { part: string }[];
  parts: Record<string, { view?: { recolour?: readonly { by?: string }[] } }>;
}

/** The caption naming the example of each param the part requires and gives no default, which
 * `partScene` draws it at, when a recolour draws that value. */
function shownAt(sceneText: string, record: PartRecord): string | undefined {
  const scene = JSON.parse(sceneText) as DrawnScene;
  const root = scene.instances[0];
  if (root === undefined) throw new Error(`${record.name}: the part scene has no instance`);
  const named = new Set<string>();
  for (const entry of scene.parts[root.part]?.view?.recolour ?? []) if (typeof entry.by === "string") named.add(entry.by);
  const labels: string[] = [];
  for (const param of record.params) {
    if (param.required !== true || param.default !== undefined || param.example === undefined) continue;
    if (!named.has(param.name)) continue;
    labels.push(typeof param.example === "number" ? si(param.example, param.unit) : param.example);
  }
  return labels.length === 0 ? undefined : `Shown at ${labels.join(" and ")}.`;
}

/** Each part's scene message, by part id, with each model pointed at its file in the registry,
 * and the sentence naming an example a recolour draws. */
export function partViews(catalog: Catalog, draw: DrawPart): Map<string, { scene: string; shown?: string }> {
  const byName = new Map(catalog.parts.map((item) => [item.record.name, item.record]));
  const closure = (name: string, seen = new Set<string>()): Set<string> => {
    if (seen.has(name)) return seen;
    seen.add(name);
    for (const dependency of byName.get(name)?.registryDependencies ?? []) closure(dependencyId(dependency), seen);
    return seen;
  };
  const views = new Map<string, { scene: string; shown?: string }>();
  for (const { record } of catalog.parts) {
    const files: [string, Uint8Array][] = [];
    const urls = new Map<string, string>();
    for (const name of closure(record.name)) {
      for (const file of byName.get(name)?.files ?? []) {
        files.push([`parts/${name}/${file.path}`, catalog.bytes(file.sha256)]);
        urls.set(`/parts/${name}/${file.path}`, at.file(file.sha256));
      }
    }
    const scene = JSON.parse(draw(record.name, files)) as { parts: Record<string, { model: string | null }> };
    for (const part of Object.values(scene.parts)) {
      if (part.model !== null) {
        const url = urls.get(part.model);
        if (url === undefined) throw new Error(`${record.name}'s view names ${part.model}, which no record lists`);
        part.model = url;
      }
    }
    const text = JSON.stringify(scene);
    views.set(record.name, { scene: text, shown: shownAt(text, record) });
  }
  return views;
}
