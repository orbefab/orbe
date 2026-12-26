// Trial. The files a build's scene needs, as the browser package takes them: `[path, bytes]`.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const ROOT = fileURLToPath(new URL("../../..", import.meta.url));
const walk = (dir, under) =>
  readdirSync(dir).flatMap((name) => {
    const path = `${dir}/${name}`;
    return statSync(path).isDirectory() ? walk(path, `${under}${name}/`) : [[`${under}${name}`, readFileSync(path)]];
  });

export function build(name) {
  const files = walk(`${ROOT}blocks/motion-${name}`, "").filter(([path]) => !path.startsWith("firmware/") && !path.startsWith("tests/"));
  const wanted = files.filter(([path]) => path.endsWith("jsonc")).map(([, bytes]) => bytes.toString());
  const taken = new Set();
  while (wanted.length > 0)
    for (const [, id] of wanted.pop().matchAll(/"type":\s*"([a-z0-9-]+)"/g)) {
      if (taken.has(id)) continue;
      taken.add(id);
      const part = walk(`${ROOT}parts/${id}`, `parts/${id}/`).filter(([path]) => !path.endsWith(".py"));
      files.push(...part);
      wanted.push(part.find(([path]) => path === `parts/${id}/part.jsonc`)[1].toString());
    }
  return files;
}
