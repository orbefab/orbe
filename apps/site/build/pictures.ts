// The pictures on the parts list's and the Blocks list's cards, and the one a link to a Block
// shows. apps/site/scripts/pictures.ts draws them into apps/site/pictures: one per listed part from
// its 3D model, and a card's, a list row's and a link's per Block from its scene as the Block runs, and
// a dark and a light one of the live view before the Block runs. manifest.json
// there keys each picture to what it was drawn from. The build copies the pictures it finds, and the
// check fails while a listed part or a Block has no picture or its key differs from the registry the
// site is built from. A release draws them on main before its tag, so between releases a card may
// show no picture.
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { shortTitle } from "../src/blocks.ts";
import { dependencyId, type FileEntry } from "../src/records.ts";
import type { Catalog } from "./catalog.ts";

export const PICTURES = resolve(import.meta.dirname, "../pictures");
export const MANIFEST = join(PICTURES, "manifest.json");
export const SCENES = join(PICTURES, "scenes.json");
/** What a person runs to draw missing or stale pictures, after scripts/site.sh. */
export const RENDER_COMMAND = "pnpm --filter @orbe/site pictures";

/** The width of a card's picture, and of a row's, which the list shows 124 wide on a screen of up to two
 * pixels to one. Each is three quarters as high. */
export const CARD_WIDTH = 480;
export const ROW_WIDTH = 248;
/** The most bytes a picture of the live view may have. */
export const SCENE_BYTES = 100_000;

/** A picture's name in the manifest: a part's id, or `blocks/` and a Block's id, or `rows/` and a
 * Block's id for the small one in a row, or `scenes/`, a
 * Block's id and `-dark` or `-light` for one of the live view, or `links/` and
 * a Block's id for the one a link to its page shows. */
export const blockPicture = (id: string) => `blocks/${id}`;
export const rowPicture = (id: string) => `rows/${id}`;
export const THEMES = ["dark", "light"] as const;
export type Theme = (typeof THEMES)[number];
export const scenePicture = (id: string, theme: Theme) => `scenes/${id}-${theme}`;
export const linkPicture = (id: string) => `links/${id}`;
/** A link's picture is a JPEG, which every app that shows links reads. */
export const pictureFile = (name: string) => join(PICTURES, `${name}.${name.startsWith("links/") ? "jpg" : "webp"}`);

/** The moment a Block's picture shows: the simulated time in milliseconds, and the part held
 * pressed from the start, as its button in the Block page's list of inputs holds it, or null for none. */
export interface Moment {
  readonly atMs: number;
  readonly press: `@${string}` | null;
}

/** About a second in, when a Block is doing what it is for, with nothing pressed. */
export const MOMENT: Moment = { atMs: 1000, press: null };
/** At rest, before the Block runs, as an embed's reader finds it: no LED lit and every screen blank. */
export const AT_REST: Moment = { atMs: 0, press: null };
/** A Block whose picture shows another moment, with why. Each is still the Block as it runs. */
export const MOMENT_OF: Readonly<Record<string, Partial<Moment>>> = {
  // LiquidCrystal_I2C's init keeps the glass dark until about 1.15 s, and both lines are written
  // by 1.19 s.
  "nano-lcd1602-i2c": { atMs: 1200 },
  // Same LiquidCrystal_I2C init plus the initial HX711 tare; both lines are written by 1.2 s.
  "nano-kitchen-scale": { atMs: 1300 },
  // The GPS finds its place at 3 s, and the display shows the distance once the GPS pauses, at 3.7 s.
  "nano-treasure-finder": { atMs: 4000 },
  // The clock starts at 06:59:55, and the lamp is on and both lines are written by 5.1 s.
  "nano-plant-light": { atMs: 5300 },
  // MD_Parola scrolls "ORBE" to the centre of the 32 x 8 display at 666 ms, 600 ms after the
  // sketch starts.
  "nano-max7219-scroll": { atMs: 666 },
  // The clock's OLED stays dark until SNTP answers at 6.14 s, and its frame is lit by 6.22 s.
  "devkitc-wifi-ntp-clock": { atMs: 6300 },
  // The LED lights only while the button is down.
  "nano-button-led": { press: "@btn1" },
  "uno-button-led": { press: "@btn1" },
};

export const momentOf = (id: string): Moment => ({ ...MOMENT, ...MOMENT_OF[id] });

/** One picture the site wants: its manifest name, the key it is drawn from, and what to draw. */
export type Wanted =
  | { readonly kind: "part"; readonly name: string; readonly id: string; readonly key: string }
  | { readonly kind: "block" | "row"; readonly name: string; readonly id: string; readonly key: string; readonly moment: Moment }
  | { readonly kind: "scene"; readonly name: string; readonly id: string; readonly key: string; readonly moment: Moment; readonly theme: Theme }
  | { readonly kind: "link"; readonly name: string; readonly id: string; readonly key: string; readonly moment: Moment; readonly title: string };

/** Each listed part id, in id order. */
export function listedParts(catalog: Catalog): string[] {
  return catalog.parts
    .filter((item) => item.listed !== false)
    .map((item) => item.record.name)
    .sort();
}

/** Each Block id the Blocks list shows, in id order. */
export function listedBlocks(catalog: Catalog): string[] {
  return catalog.blocks.map((item) => item.record.name).sort();
}

/** The key a picture of part `id` is rendered from: its GLB's SHA-256 as the registry records it.
 * A part drawn with the parts it is built from, such as a board, has several models, and its
 * key is the SHA-256 of their SHA-256s, sorted, one per line. Null for a part with no model. */
export function pictureKey(catalog: Catalog, id: string): string | null {
  const byName = new Map(catalog.parts.map((item) => [item.record.name, item.record]));
  const seen = new Set<string>();
  const models = new Set<string>();
  const visit = (name: string) => {
    if (seen.has(name)) return;
    seen.add(name);
    const record = byName.get(name);
    if (record === undefined) return;
    for (const file of record.files) if (file.path.endsWith(".glb")) models.add(file.sha256);
    for (const dependency of record.registryDependencies) visit(dependencyId(dependency));
  };
  visit(id);
  const sorted = [...models].sort();
  if (sorted.length === 0) return null;
  if (sorted.length === 1) return sorted[0] as string;
  return createHash("sha256").update(sorted.join("\n")).digest("hex");
}

/** A Block file that does not change how the Block runs or looks: its README, block.jsonc, its
 * tests, and firmware/, which holds the sketch's sources and licences. The binary the scene runs
 * is under build/. Any other file, such as scene.jsonc, is in the key. */
const notShownByBlock = (path: string) =>
  path === "README.md" || path === "block.jsonc" || path.startsWith("tests/") || path.startsWith("firmware/");

/** A part file that does not change how the part runs or looks: a licence or a notice. */
const notShownByPart = (path: string) => path === "REUSE.toml" || /(^|\/)(LICENSE|NOTICE)[^/]*$/.test(path);

/** The fields of part.jsonc that are its card's and its page's text, and no input of a scene. `uses`
 * pins the versions of the parts inside it, whose own files are already in the key. */
const PART_PROSE = ["version", "title", "summary", "tags", "license", "docs", "real", "buy", "not_simulated", "listed", "uses"];

/** JSONC as orbe reads it: JSON with `//` and block comments and trailing commas. */
export function parseJsonc(text: string): unknown {
  let out = "";
  let comma = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i] as string;
    if (ch === "/" && text[i + 1] === "/") {
      while (i < text.length && text[i] !== "\n") i++;
      continue;
    }
    if (ch === "/" && text[i + 1] === "*") {
      const end = text.indexOf("*/", i + 2);
      if (end < 0) throw new Error("a block comment does not end");
      i = end + 1;
      continue;
    }
    if (/\s/.test(ch)) continue;
    if (comma && ch !== "}" && ch !== "]") out += ",";
    comma = false;
    if (ch === ",") {
      comma = true;
      continue;
    }
    if (ch !== '"') {
      out += ch;
      continue;
    }
    const start = i;
    for (i += 1; i < text.length && text[i] !== '"'; i++) if (text[i] === "\\") i++;
    out += text.slice(start, i + 1);
  }
  return JSON.parse(out) as unknown;
}

const sha256 = (data: string | Uint8Array) => createHash("sha256").update(data).digest("hex");

/** A part file's hash in a Block picture's key. part.jsonc counts without its prose fields and
 * comments, so a reworded summary or a new buy link keeps the picture. */
function partFileHash(catalog: Catalog, part: string, file: FileEntry): string {
  if (file.path !== "part.jsonc") return file.sha256;
  const text = new TextDecoder().decode(catalog.bytes(file.sha256));
  let fields: Record<string, unknown>;
  try {
    fields = parseJsonc(text) as Record<string, unknown>;
  } catch (error) {
    throw new Error(`${part}'s part.jsonc does not read: ${error instanceof Error ? error.message : String(error)}`);
  }
  for (const key of PART_PROSE) delete fields[key];
  return sha256(JSON.stringify(fields));
}

/** The key a picture of Block `id` at `moment` is rendered from: the SHA-256 of what the Block page's player
 * loads and the picture can show, and the moment, such as `sha256:… at 1000 ms holding @btn1`. What it loads is the Block's files and every file of each part at the version the Block
 * pins, at the paths the Worker opens them at, one `<sha256>  <path>` line each, sorted. The
 * Block's README, block.jsonc, tests and firmware/ sources are left out, and so are each part's
 * licences and the prose fields of its part.jsonc, so a new Block or part version that changes
 * only those keeps the picture. The engine is not in the key, so a change that makes a Block run
 * differently redraws with `-- --all`. */
export function blockPictureKey(catalog: Catalog, id: string, { atMs, press }: Moment = momentOf(id)): string {
  const item = catalog.blocks.find((each) => each.record.name === id);
  if (item === undefined) throw new Error(`the registry has no Block ${id}`);
  const lines: string[] = [];
  for (const file of item.record.files) if (!notShownByBlock(file.path)) lines.push(`${file.sha256}  ${file.path}`);
  for (const dependency of item.record.registryDependencies) {
    const name = dependencyId(dependency);
    const version = dependency.slice(name.length + 1);
    const part = catalog.record(name, version);
    if (part === undefined) throw new Error(`Block ${id} runs ${dependency}, which the registry does not have`);
    for (const file of part.files) {
      if (!notShownByPart(file.path)) lines.push(`${partFileHash(catalog, name, file)}  parts/${name}/${file.path}`);
    }
  }
  return `sha256:${sha256(lines.sort().join("\n"))} at ${atMs} ms${press === null ? "" : ` holding ${press}`}`;
}

/** Every picture the site wants: the parts', the Blocks', their rows', their live views' and their links', each in id order. A part with no model has none. */
export function wantedPictures(catalog: Catalog): Wanted[] {
  const parts = listedParts(catalog).flatMap((id): Wanted[] => {
    const key = pictureKey(catalog, id);
    return key === null ? [] : [{ kind: "part", name: id, id, key }];
  });
  const blocks = [...catalog.blocks]
    .map(({ record }) => ({ id: record.name, title: shortTitle(record.title), key: blockPictureKey(catalog, record.name), moment: momentOf(record.name) }))
    .sort((a, b) => (a.id < b.id ? -1 : 1));
  return [
    ...parts,
    ...blocks.map(({ id, key, moment }): Wanted => ({ kind: "block", name: blockPicture(id), id, key, moment })),
    ...blocks.map(({ id, key, moment }): Wanted => ({ kind: "row", name: rowPicture(id), id, key, moment })),
    ...blocks.flatMap(({ id }) =>
      THEMES.map((theme): Wanted => ({ kind: "scene", name: scenePicture(id, theme), id, key: blockPictureKey(catalog, id, AT_REST), moment: AT_REST, theme })),
    ),
    ...blocks.map(({ id, key, moment, title }): Wanted => ({ kind: "link", name: linkPicture(id), id, key: `${key} named ${title}`, moment, title })),
  ];
}

/** Picture name to the key it was rendered from. */
export function readManifest(): Record<string, string> {
  if (!existsSync(MANIFEST)) return {};
  return JSON.parse(readFileSync(MANIFEST, "utf8")) as Record<string, string>;
}

/** How wide and how high each Block's circuit is in its pictures of the live view, as shares of a
 * picture's width. The page places the picture with them. */
export function readScenes(): Record<string, readonly [wide: number, high: number]> {
  if (!existsSync(SCENES)) return {};
  return JSON.parse(readFileSync(SCENES, "utf8")) as Record<string, readonly [number, number]>;
}

export function manifestText(manifest: Readonly<Record<string, unknown>>): string {
  const sorted = Object.fromEntries(Object.keys(manifest).sort().map((name) => [name, manifest[name]]));
  return `${JSON.stringify(sorted, null, 2)}\n`;
}

/** One line per wanted picture that is missing or stale, and per picture of a part or Block the
 * site does not list. Empty when every picture is current. */
export function pictureProblems(catalog: Catalog): string[] {
  const manifest = readManifest();
  const wanted = wantedPictures(catalog);
  const problems: string[] = [];
  for (const { kind, name, id, key } of wanted) {
    const had = manifest[name];
    const what = kind === "part" ? id : `Block ${id}`;
    const picture = { part: "picture", block: "picture", row: "small picture", scene: "picture of the live view", link: "link picture" }[kind];
    if (had === undefined || !existsSync(pictureFile(name))) problems.push(`${what} has no ${picture}`);
    else if (had !== key)
      problems.push(
        kind === "part"
          ? `${id}'s picture is stale: it was drawn from model ${had.slice(0, 12)}, and the registry has ${key.slice(0, 12)}`
          : `Block ${id}'s ${picture} is stale: it was drawn from ${had}, and the registry has ${key}`,
      );
  }
  const names = new Set(wanted.map((each) => each.name));
  for (const name of Object.keys(manifest)) if (!names.has(name)) problems.push(`${name} has a picture, and the site does not list it`);
  return problems;
}

/** A WebP without the sRGB profile Chromium writes in it. A browser reads a picture with none as sRGB,
 * so it looks the same, 464 bytes smaller. */
export function withoutProfile(webp: Buffer): Buffer {
  const chunks = [webp.subarray(0, 12)];
  for (let at = 12; at < webp.length; ) {
    const size = webp.readUInt32LE(at + 4);
    const chunk = Buffer.from(webp.subarray(at, at + 8 + size + (size % 2)));
    const name = chunk.toString("latin1", 0, 4);
    // The first byte of VP8X says which chunks follow, and 0x20 is the profile.
    if (name === "VP8X") chunk.writeUInt8(chunk.readUInt8(8) & ~0x20, 8);
    if (name !== "ICCP") chunks.push(chunk);
    at += chunk.length;
  }
  const out = Buffer.concat(chunks);
  out.writeUInt32LE(out.length - 8, 4);
  return out;
}
