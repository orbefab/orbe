// Makes a project folder of one of the wishes in try/wishes, with the parts its scene uses.
// usage: node try/wish.mjs <wish> <things file> <out>
import { cpSync, existsSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";

const [wish, things, out] = process.argv.slice(2);
const root = join(import.meta.dirname, "..");
rmSync(out, { recursive: true, force: true });
cpSync(join(root, "try/wishes", wish), out, { recursive: true, filter: (path) => !/things-\w+\.jsonc$/.test(path) });
cpSync(things, join(out, "things.jsonc"));
const uses = (file) => [...readFileSync(file, "utf8").matchAll(/"type":\s*"([a-z0-9-]+)"/g)].map(([, id]) => id);
const seen = new Set();
for (const todo = uses(join(out, "scene.jsonc")); todo.length > 0; ) {
  const id = todo.pop();
  const part = join(root, "parts", id);
  if (seen.has(id) || !existsSync(join(part, "part.jsonc"))) continue;
  seen.add(id);
  cpSync(part, join(out, "parts", id), { recursive: true });
  todo.push(...uses(join(part, "part.jsonc")));
}
