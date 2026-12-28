// One file per Block with everything the player reads from the registry to start it, so a start asks for
// one file that a browser keeps, and not for each of about a hundred.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { SCENE } from "../src/pack.ts";
import type { BlockRecord, IndexRow, ItemRecord } from "../src/records.ts";

export interface Pack {
  /** The path under /orbe/. Files in `assets/` keep for a year, so its name has the hash of its bytes. */
  readonly path: string;
  readonly bytes: Buffer;
}

/** The pack of `block`, from the registry folder `dir`: the index rows it needs, its record and its
 * parts' records, and each of their files, all as the registry serves them, with `scene`, the text of
 * the scene message its session sends first. src/pack.ts reads it. */
export function blockPack(dir: string, block: BlockRecord, scene: string): Pack {
  const index = JSON.parse(readFileSync(join(dir, "index.json"), "utf8")) as { format: number; items: readonly IndexRow[] };
  const wanted = new Set([`${block.name}@${block.version}`, ...block.registryDependencies]);
  const rows = index.items.filter((row) => wanted.has(`${row.name}@${row.version}`));
  const files = new Map([["index.json", Buffer.from(JSON.stringify({ format: index.format, items: rows }))]]);
  for (const { url } of rows) {
    const record = readFileSync(join(dir, url));
    files.set(url, record);
    for (const file of (JSON.parse(record.toString("utf8")) as ItemRecord).files) files.set(file.url, readFileSync(join(dir, file.url)));
  }
  files.set(SCENE, Buffer.from(scene));
  const list = JSON.stringify([...files].map(([path, bytes]) => [path, bytes.length]));
  const bytes = Buffer.concat([Buffer.from(`${list}\n`), ...files.values()]);
  const hash = createHash("sha256").update(bytes).digest("hex").slice(0, 16);
  // Cloudflare compresses a text file, and has no type for a 3D model that it does.
  return { path: `assets/${block.name}-${hash}.txt`, bytes };
}
