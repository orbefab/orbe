// The catalog's items as the tests of this folder see them: what the repo has, and what the site lists.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { compareVersions } from "@orbe/viewer/registry";
import { parseJsonc } from "../build/pictures.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const FILES = { parts: "part.jsonc", blocks: "block.jsonc" } as const;

function git(args: readonly string[]): string {
  return execFileSync("git", args, { cwd: REPO_ROOT, encoding: "utf8" });
}

const unlistedIn = (manifest: string) => new Set((parseJsonc(manifest) as { unlisted?: readonly string[] }).unlisted ?? []);

// The site lists an item when the newest release tag that contains it does.
function publishedListed(kind: keyof typeof FILES): string[] {
  const tags = git(["tag", "-l", "v[0-9]*"])
    .split("\n")
    .filter((tag) => /^v\d+\.\d+\.\d+$/.test(tag) && compareVersions(tag.slice(1), "0.2.0") >= 0)
    .sort((a, b) => compareVersions(a.slice(1), b.slice(1)));
  const listed = new Map<string, boolean>();
  for (const tag of tags) {
    const hidden = unlistedIn(git(["show", `${tag}:registry.jsonc`]));
    for (const path of git(["ls-tree", "-r", "--name-only", tag, kind]).split("\n")) {
      const [folder, name, file, more] = path.split("/");
      if (folder === kind && name !== undefined && file === FILES[kind] && more === undefined) listed.set(name, !hidden.has(name));
    }
  }
  return [...listed].flatMap(([name, on]) => (on ? [name] : []));
}

export function repoItems(kind: keyof typeof FILES): { existing: string[]; listed: string[] } {
  const folder = join(REPO_ROOT, kind);
  const existing = readdirSync(folder)
    .filter((entry) => existsSync(join(folder, entry, FILES[kind])))
    .sort();
  const unlisted = unlistedIn(readFileSync(join(REPO_ROOT, "registry.jsonc"), "utf8"));
  const listed = new Set(existing.filter((id) => !unlisted.has(id)));
  for (const name of publishedListed(kind)) listed.add(name);
  return { existing, listed: [...listed].sort() };
}
