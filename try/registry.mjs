// Writes the trial's Blocks and every part they use as a registry a page can load, the list of the
// builds the page offers, and their steps. A name with a + is there with no line in the list.
// usage: node try/registry.mjs <out> <block>...
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";

const [pack, ...blocks] = process.argv.slice(2);
const out = join(pack, "registry");
const root = new URL("..", import.meta.url).pathname;
const LICENSE = "MIT OR Apache-2.0";
const walk = (dir) => readdirSync(dir).flatMap((name) => (statSync(join(dir, name)).isDirectory() ? walk(join(dir, name)) : [join(dir, name)]));
const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");
const said = (text, key) => new RegExp(`"${key}":\\s*"((?:[^"\\\\]|\\\\.)*)"`).exec(text)?.[1];
const partAt = (id) => [join(root, "try/parts", id), join(root, "parts", id)].find((dir) => existsSync(join(dir, "part.jsonc")));
const inside = (text) => [...text.matchAll(/"type":\s*"([a-z0-9-]+)"/g)].map(([, id]) => id).filter((id) => partAt(id) !== undefined);

rmSync(out, { recursive: true, force: true });
mkdirSync(join(out, "files"), { recursive: true });
mkdirSync(join(pack, "guides"), { recursive: true });
const items = [];
function put(type, name, dir, skip, dependencies) {
  const about = readFileSync(join(dir, `${type}.jsonc`), "utf8");
  const version = said(about, "version") ?? "0.1.0";
  const files = walk(dir)
    .map((file) => ({ path: relative(dir, file), bytes: readFileSync(file) }))
    .filter(({ path }) => !skip.test(path))
    .sort((a, b) => (a.path < b.path ? -1 : 1))
    .map(({ path, bytes }) => {
      const sha256 = sha(bytes);
      writeFileSync(join(out, "files", sha256), bytes);
      return { path, url: `files/${sha256}`, sha256, bytes: bytes.length, license: LICENSE };
    });
  const about_ = { title: said(about, "title") ?? name, description: said(about, "summary") ?? "", categories: [] };
  const record = { type, format: 1, name, version, ...about_, license: LICENSE, registryDependencies: dependencies, files, hash: `sha256:${sha(files.map(({ path, sha256 }) => `${sha256}  ${path}\n`).join(""))}` };
  const body = Buffer.from(JSON.stringify(record));
  const url = `${name}@${version}.json`;
  writeFileSync(join(out, url), body);
  items.push({ name, type, version, ...about_, url, sha256: sha(body), bytes: body.length });
  return `${name}@${version}`;
}

const parts = new Map();
const projects = [];
const reach = (ids) => {
  const all = new Set();
  const todo = [...ids];
  while (todo.length > 0) {
    const id = todo.pop();
    if (all.has(id)) continue;
    all.add(id);
    todo.push(...inside(readFileSync(join(partAt(id), "part.jsonc"), "utf8")));
  }
  return [...all].sort();
};
for (const asked of blocks) {
  const block = asked.replace("+", "");
  const dir = [join(root, "try/blocks", block), join(root, "blocks", block)].find((each) => existsSync(each));
  const uses = reach(inside(readFileSync(join(dir, "scene.jsonc"), "utf8"))).map((id) => {
    if (!parts.has(id)) parts.set(id, put("part", id, partAt(id), /model\.py$|README/, []));
    return parts.get(id);
  });
  put("block", block, dir, /^guide\.|^tests\//, uses);
  const guide = existsSync(join(dir, "guide.json"));
  if (guide) copyFileSync(join(dir, "guide.json"), join(pack, "guides", `${block}.json`));
  const about = readFileSync(join(dir, "block.jsonc"), "utf8");
  if (asked === block) projects.push({ id: block, title: said(about, "title"), says: said(about, "summary"), guide });
}
writeFileSync(join(out, "index.json"), JSON.stringify({ format: 1, name: "@orbefab", homepage: "https://orbefab.com/orbe", items: items.sort((a, b) => (a.name < b.name ? -1 : 1)) }));
writeFileSync(join(pack, "projects.json"), JSON.stringify(projects, null, 2));
console.log(`${blocks.length} Blocks and ${parts.size} parts`);
