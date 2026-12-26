// Trial. Writes the page as one HTML file that opens from the disk, with no server.
//   node page.mjs <package folder> <out.html>
import { readFileSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { build } from "./files.mjs";

const [folder, out] = process.argv.slice(2);
const here = (name) => readFileSync(new URL(name, import.meta.url), "utf8");
// Classic scripts, since a page from the disk loads no module: every export becomes a plain name.
const plain = (text) => text.replace(/^import [^;]*;$/gm, "").replace(/^export (default [^;]*;|\{[^}]*\};?)$/gm, "").replace(/^export /gm, "").replaceAll("import.meta.url", "location.href");
const blob = [], index = {};
let at = 0;
const seen = new Map();
for (const name of ["arm", "lid", "cart"])
  index[name] = build(name).map(([path, bytes]) => {
    const key = `${path} ${bytes.length}`;
    if (!path.startsWith("parts/") || !seen.has(key)) { seen.set(key, at); blob.push(bytes); at += bytes.length; }
    return [path, seen.get(key), bytes.length];
  });
const head = Buffer.from(JSON.stringify(index)), size = Buffer.alloc(4);
size.writeUInt32LE(head.length);
const data = {
  wasm: readFileSync(`${folder}/orbe_wasm_bg.wasm`),
  worker: Buffer.from(plain(readFileSync(`${folder}/orbe_wasm.js`, "utf8")) + here("worker.js")),
  files: Buffer.concat([size, head, ...blob]),
};
const tags = Object.entries(data).map(([id, bytes]) => `<script type="text/plain" id="${id}">${gzipSync(bytes, { level: 9 }).toString("base64")}</script>`);
const code = ["draw.js", "stage.js", "app.js"].map((name) => plain(here(name))).join("\n");
writeFileSync(out, here("page.html").replace("<!--data-->", () => `${tags.join("\n")}\n<script>(() => {\n${code}\n})();</script>`));
console.log(`${out}: ${(readFileSync(out).length / 1e6).toFixed(1)} MB`);
