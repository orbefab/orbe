// The pictures on the parts list's and the Blocks list's cards. A release draws them from its
// tag with `orbe render --cards` (scripts/pictures.sh) and ships them as pictures.tar.gz beside
// catalog.tar.gz. ORBE_SITE_PICTURES names the folder that archive unpacks to, which holds
// parts/<id>.webp for each listed part with a model and blocks/<id>.webp for each Block. The
// build copies each picture it finds, and a card with none shows without one.
import { join, resolve } from "node:path";
import type { Catalog } from "./catalog.ts";

const REPO = resolve(import.meta.dirname, "../../..");

/** The folder ORBE_SITE_PICTURES names, from the repo root, or null when it names none. */
export function picturesDir(): string | null {
  const dir = process.env.ORBE_SITE_PICTURES;
  return dir === undefined || dir === "" ? null : resolve(REPO, dir);
}

export const pictureFile = (dir: string, kind: "parts" | "blocks", id: string) => join(dir, kind, `${id}.webp`);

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
