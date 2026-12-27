// Builds the view into dist/view.html, one file with its script, style and faces inside, and the
// trial's chat page into dist/trial/.
import { rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { build } from "vite";

const HERE = import.meta.dirname;
rmSync(resolve(HERE, "dist"), { recursive: true, force: true });

const built = await build({
  root: HERE,
  configFile: false,
  logLevel: "warn",
  plugins: [react(), tailwindcss()],
  build: {
    write: false,
    target: "es2023",
    cssCodeSplit: false,
    chunkSizeWarningLimit: 4000,
    rolldownOptions: { input: resolve(HERE, "view/main.tsx"), output: { format: "es", codeSplitting: false } },
  },
});
const files = (Array.isArray(built) ? built : [built]).flatMap((each) => ("output" in each ? each.output : []));
let script = "";
let style = "";
for (const file of files) {
  if (file.type === "chunk") script += file.code;
  else if (file.fileName.endsWith(".css")) style += String(file.source);
  else throw new Error(`${file.fileName} would be a second file, and an app takes one`);
}
// A script ends at the first `</script`, inside a string too.
const inline = script.replaceAll("</script", "<\\/script").replaceAll("<!--", "<\\!--");
writeFileSync(
  resolve(HERE, "dist-view.html"),
  `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>orbe</title><style>${style}</style></head><body><div id="root"></div><script type="module">${inline}</script></body></html>`,
);

await build({
  root: resolve(HERE, "trial/page"),
  configFile: false,
  logLevel: "warn",
  base: "./",
  plugins: [react(), tailwindcss()],
  build: { outDir: resolve(HERE, "dist/trial"), emptyOutDir: true, chunkSizeWarningLimit: 4000, rolldownOptions: { input: { index: resolve(HERE, "trial/page/index.html") } } },
});
const { renameSync } = await import("node:fs");
renameSync(resolve(HERE, "dist-view.html"), resolve(HERE, "dist/view.html"));
