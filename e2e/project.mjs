// Lays out a project of the scene files in `from`, or none, with this repo's parts/ as its own
// `parts/`. A project reads only inside its folder, and a Block reads the parts/ beside blocks/
// only in a registry's folder, so a scene the tests write elsewhere carries its parts, as a
// folder `orbe add` filled does. Each part file is a hard link to the repo's, or a copy where a
// link cannot be made.
import { copyFileSync, cpSync, linkSync, mkdirSync, readdirSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");

/** Empties `to`, copies the files in `from` into it when `from` is given, and gives it this
 * repo's parts/ as `to/parts`. Both paths are from the repo's folder. */
export function project(to, from) {
  const dir = join(repo, to);
  rmSync(dir, { recursive: true, force: true });
  if (from === undefined) mkdirSync(dir, { recursive: true });
  else cpSync(join(repo, from), dir, { recursive: true });
  mirror(join(repo, "parts"), join(dir, "parts"));
}

function mirror(from, to) {
  mkdirSync(to, { recursive: true });
  for (const entry of readdirSync(from, { withFileTypes: true })) {
    const source = join(from, entry.name);
    const target = join(to, entry.name);
    if (entry.isDirectory()) {
      mirror(source, target);
      continue;
    }
    try {
      linkSync(source, target);
    } catch {
      copyFileSync(source, target);
    }
  }
}
