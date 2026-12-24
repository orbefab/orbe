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

interface Manifest {
  readonly unlisted?: readonly string[];
  readonly unlaunched?: readonly string[];
}

const manifestOf = (text: string) => parseJsonc(text) as Manifest;

// The items a release's index does not offer. One that waits for its launch is not in the index at all.
const hiddenIn = ({ unlisted = [], unlaunched = [] }: Manifest) => new Set([...unlisted, ...unlaunched]);

// The site lists an item when the newest release tag that contains it does.
function publishedListed(kind: keyof typeof FILES): string[] {
  const tags = git(["tag", "-l", "v[0-9]*"])
    .split("\n")
    .filter((tag) => /^v\d+\.\d+\.\d+$/.test(tag) && compareVersions(tag.slice(1), "0.2.0") >= 0)
    .sort((a, b) => compareVersions(a.slice(1), b.slice(1)));
  const listed = new Map<string, boolean>();
  for (const tag of tags) {
    const hidden = hiddenIn(manifestOf(git(["show", `${tag}:registry.jsonc`])));
    for (const path of git(["ls-tree", "-r", "--name-only", tag, kind]).split("\n")) {
      const [folder, name, file, more] = path.split("/");
      if (folder === kind && name !== undefined && file === FILES[kind] && more === undefined) listed.set(name, !hidden.has(name));
    }
  }
  return [...listed].flatMap(([name, on]) => (on ? [name] : []));
}

export function repoItems(kind: keyof typeof FILES): { existing: string[]; listed: string[] } {
  const folder = join(REPO_ROOT, kind);
  const manifest = manifestOf(readFileSync(join(REPO_ROOT, "registry.jsonc"), "utf8"));
  const waiting = new Set(manifest.unlaunched);
  const existing = readdirSync(folder)
    .filter((entry) => existsSync(join(folder, entry, FILES[kind])) && !waiting.has(entry))
    .sort();
  const hidden = hiddenIn(manifest);
  const listed = new Set(existing.filter((id) => !hidden.has(id)));
  for (const name of publishedListed(kind)) listed.add(name);
  return { existing, listed: [...listed].sort() };
}

/** What `parts/<id>/part.jsonc` or `blocks/<id>/block.jsonc` says of itself, and the parts of a Block's scene. */
export interface RepoItem {
  readonly title: string;
  readonly tags?: readonly string[];
  readonly real?: { readonly maker?: string | null; readonly number?: string | null };
  readonly board?: string;
}

const readJsonc = (...path: readonly string[]) => parseJsonc(readFileSync(join(REPO_ROOT, ...path), "utf8"));

export const repoItem = (kind: keyof typeof FILES, id: string) => readJsonc(kind, id, FILES[kind]) as RepoItem;

/** The ids of the parts a Block's scene places, each once. */
export const repoSceneParts = (id: string): string[] => [
  ...new Set(Object.values((readJsonc("blocks", id, "scene.jsonc") as { parts: Readonly<Record<string, { type: string }>> }).parts).map(({ type }) => type)),
];
