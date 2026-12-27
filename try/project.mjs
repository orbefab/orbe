// Opens a project folder in orbe-wasm, as the page does, with no browser.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";

const walk = (dir) => readdirSync(dir).flatMap((name) => (name.startsWith(".") ? [] : statSync(join(dir, name)).isDirectory() ? walk(join(dir, name)) : [join(dir, name)]));

/** The files of the project at `folder`, by their path in it. A board's own parts/ move up beside it. */
function filesOf(folder, scene) {
  const files = new Map();
  for (const path of walk(folder)) {
    const at = relative(folder, path).split("\\").join("/");
    if (/^(parts|build|boards|firmware)\//.test(at) || at.endsWith(".pio")) files.set(at, readFileSync(path));
  }
  for (const [at, bytes] of [...files]) {
    const deep = /^parts\/.*\/parts\/([^/]+\/.*)$/.exec(at);
    if (deep !== null && !files.has(`parts/${deep[1]}`)) files.set(`parts/${deep[1]}`, bytes);
  }
  files.set("scene.jsonc", readFileSync(scene));
  files.set("block.jsonc", Buffer.from(JSON.stringify({ format: 1, block: "my-project" })));
  return files;
}

/** The scene message of the project, and its things.jsonc or null. */
export async function openProject(asked, wasm) {
  const given = resolve(asked);
  if (!existsSync(given)) throw new Error(`there is no ${given}`);
  const scene = statSync(given).isDirectory() ? join(given, "scene.jsonc") : given;
  if (!existsSync(scene)) throw new Error(`there is no ${scene}`);
  const folder = dirname(scene);
  const { default: init, Block, Session } = await import(new URL("orbe_wasm.js", wasm));
  await init({ module_or_path: readFileSync(new URL("orbe_wasm_bg.wasm", wasm)) });
  const { giveBuiltIn } = await import(new URL("orbe_wasm.js", wasm));
  const block = new Block();
  for (const [path, bytes] of filesOf(folder, scene)) block.add(path, bytes);
  for (const name of block.builtInsNeeded()) giveBuiltIn(name, readFileSync(new URL(name, wasm)));
  const session = Session.open("my-project", block);
  const things = join(folder, "things.jsonc");
  return { folder, session, scene: JSON.parse(session.messages()[0]), things: existsSync(things) ? readFileSync(things, "utf8") : null };
}
