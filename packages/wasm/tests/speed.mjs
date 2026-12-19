// Times every AVR Block of a registry build, and each test scene SCENES names, in the package's
// worker.js, in headless Chromium, and reports each one's play rate and first-picture time. It is
// a report and holds no Block to a bar. CI's `block speed` job holds each Block to its floor, from
// its session on the CI runner (scripts/block-timing.sh). Each run is one row, and the report is
// made from rows. A Worker run is the page's dedicated Worker, unthrottled. Runs are interleaved,
// so run 1 of every Block comes before any run 2. docs/wasm.md#speed says more.
// Usage: node packages/wasm/tests/speed.mjs PKG_DIR REGISTRY_DIR [--profile BLOCK]
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { loadavg } from "node:os";
import { extname, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { chromium } from "@playwright/test";
import { loadBlock } from "../../viewer/src/registry.ts";

const RUNS = 5;
const WARM_MS = 200;
const SIM_MS = 2000;
/** A run stops timing once this much wall time has passed after its first tick, so a Block far
 * below real time still reports its rate without a long wait. */
const SPAN_WALL_MS = 2000;
const PROFILE_TOP = 15;
const PROFILE_INTERVAL_US = 100;

/** Dedicated Worker, unthrottled. */
const WORKER = { label: "Worker 1x", where: "worker", throttle: 1 };

/** The page's main thread under Chrome's 4x CPU throttle. The throttle does not reach a Worker.
 * `--profile` samples this thread. */
const MAIN = { label: "main thread 4x", where: "main", throttle: 4 };

const args = process.argv.slice(2);
const at = args.indexOf("--profile");
const profiled = at >= 0 ? args.splice(at, 2)[1] : undefined;
const [pkgDir, registryDir] = args;
if (pkgDir === undefined || registryDir === undefined || (at >= 0 && profiled === undefined)) {
  console.error("usage: node packages/wasm/tests/speed.mjs PKG_DIR REGISTRY_DIR [--profile BLOCK]");
  process.exit(2);
}

const index = pathToFileURL(`${resolve(registryDir)}/index.json`);
const readBytes = async (url) => new Uint8Array(await readFile(url));
const ids = JSON.parse(await readFile(index, "utf8"))
  .items.filter((row) => row.type === "block")
  .map((row) => row.name)
  .filter((name, i, all) => all.indexOf(name) === i);
// Scenes timed beside the Blocks that no Block holds. Each is a Block's files with its scene.jsonc
// replaced by the file named, here in tests/speed, and the parts of the Blocks named added.
// - uno-lcd1602 is nano-lcd1602's sketch on an Uno. Each of the LCD's pin edges loads the 5 V rail,
//   which USB feeds through Q1. While Q1's capacitance sat on that rail, the steps after each edge
//   crept through its 15 ps mode and the scene played about 0.08x. With Q1's on-resistance in its
//   place it plays about 0.83x, where nano-lcd1602 plays about 0.95x.
const SCENES = {
  "uno-lcd1602": { block: "nano-lcd1602", scene: "uno-lcd1602.jsonc", parts: ["uno-button-led"] },
};
for (const id of Object.keys(SCENES)) {
  if (ids.includes(id)) {
    console.error(`speed: SCENES names ${id}, which is also a Block`);
    process.exit(2);
  }
}
ids.push(...Object.keys(SCENES));
if (profiled !== undefined && !ids.includes(profiled)) {
  console.error(`speed: the registry has no Block ${profiled}. It has ${ids.join(", ")}`);
  process.exit(2);
}
// An ESP32-S3 Block (`devkitc-*`) is not timed here, because it is not real time.
const measured = ids.filter((id) => !id.startsWith("devkitc-"));
/** A test scene's files: its Block's, its own scene.jsonc, and the parts of the Blocks it names. */
async function sceneFiles({ block, scene, parts }) {
  const { files } = await loadBlock(index, block, readBytes);
  files.set("scene.jsonc", await readBytes(resolve(import.meta.dirname, "speed", scene)));
  for (const from of parts) {
    const more = (await loadBlock(index, from, readBytes)).files;
    for (const [path, bytes] of more) if (path.startsWith("parts/")) files.set(path, bytes);
  }
  return files;
}

const blocks = new Map();
for (const id of ids) {
  const files = SCENES[id] === undefined ? (await loadBlock(index, id, readBytes)).files : await sceneFiles(SCENES[id]);
  blocks.set(id, JSON.stringify([...files].map(([path, bytes]) => [path, Buffer.from(bytes).toString("base64")])));
}

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const ROOTS = [
  ["/pkg/", resolve(pkgDir)],
  ["/", resolve(import.meta.dirname, "speed")],
];
const server = createServer(async (request, response) => {
  const path = decodeURIComponent(new URL(request.url ?? "/", "http://localhost").pathname);
  const block = path.startsWith("/block/") ? blocks.get(path.slice("/block/".length)) : undefined;
  if (block !== undefined) {
    response.writeHead(200, { "Content-Type": "application/json" }).end(block);
    return;
  }
  const [prefix, dir] = ROOTS.find(([prefix]) => path.startsWith(prefix));
  const file = resolve(dir, path.slice(prefix.length));
  try {
    if (!file.startsWith(`${dir}/`)) throw new Error(`${path} is outside ${dir}`);
    const body = await readFile(file);
    response.writeHead(200, { "Content-Type": TYPES[extname(file)] ?? "application/octet-stream" }).end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const base = `http://127.0.0.1:${server.address().port}`;

let executablePath = process.env.ORBE_CHROMIUM;
if (executablePath === undefined || executablePath === "") executablePath = chromium.executablePath();
let browser;
try {
  browser = await chromium.launch({ executablePath, headless: true });
} catch (error) {
  console.error(`speed: no Chromium at ${executablePath}. This check installs no browser. Set ORBE_CHROMIUM,`);
  console.error("or install the one Playwright expects with `pnpm exec playwright install chromium`.");
  console.error(error.message);
  server.close();
  process.exit(2);
}

/** One run in a fresh page. With `profile`, the result also holds the CPU profile of the timed
 * span. With `maxSpanWallMs`, the timed span stops early once that wall time elapses after at
 * least one tick. */
async function measure(block, mode, { profile = false, maxSpanWallMs = null } = {}) {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  try {
    await page.goto(`${base}/index.html`);
    await page.waitForFunction(() => window.speedReady === true);
    const cdp = await page.context().newCDPSession(page);
    let recorded = null;
    if (profile) {
      await cdp.send("Profiler.enable");
      await cdp.send("Profiler.setSamplingInterval", { interval: PROFILE_INTERVAL_US });
      recorded = new Promise((done) => cdp.once("Profiler.consoleProfileFinished", (event) => done(event.profile)));
    }
    await cdp.send("Emulation.setCPUThrottlingRate", { rate: mode.throttle });
    const job = { block, where: mode.where, warmMs: WARM_MS, simMs: SIM_MS, maxSpanWallMs, profile };
    const out = await page.evaluate((job) => window.speed(job), job);
    if (recorded !== null) out.profile = await recorded;
    if (errors.length > 0) throw new Error(errors.join("; "));
    const expected = Math.round(out.simMs / 16);
    const fullSpan = maxSpanWallMs === null;
    if ((fullSpan && Math.abs(out.simMs - SIM_MS) > 16) || out.ticks < 1 || out.ticks !== expected) {
      throw new Error(`${block} ran ${out.simMs} simulated ms in ${out.ticks} ticks, expected ${fullSpan ? SIM_MS : "at least 16"} in ${expected}`);
    }
    if (mode.where === "worker" && typeof out.firstPictureMs !== "number") {
      throw new Error(`${block} reported no first-picture time`);
    }
    return out;
  } finally {
    await page.close();
  }
}

const load = () => loadavg().map((n) => n.toFixed(2)).join(" ");

if (profiled !== undefined) {
  const mode = MAIN;
  const out = await measure(profiled, mode, { profile: true });
  const profile = out.profile;
  const nodes = new Map(profile.nodes.map((node) => [node.id, node]));
  const self = new Map();
  for (const id of profile.samples) {
    const name = (nodes.get(id).callFrame.functionName || "(anonymous)").replace(/\[[0-9a-f]{16}\]/g, "");
    self.set(name, (self.get(name) ?? 0) + 1);
  }
  const total = profile.samples.length;
  console.log(`speed: ${profiled}, ${mode.label}, ${(out.wallMs / out.simMs * 1000).toFixed(1)} ms per simulated s, ${total} samples every ${PROFILE_INTERVAL_US} us, Chromium ${browser.version()}`);
  console.log("self   function");
  for (const [name, count] of [...self].sort((a, b) => b[1] - a[1]).slice(0, PROFILE_TOP)) {
    console.log(`${((100 * count) / total).toFixed(1).padStart(5)}% ${name}`);
  }
  await browser.close();
  server.close();
  process.exit(0);
}

const aside = ids.filter((id) => !measured.includes(id));
if (aside.length > 0) console.log(`speed: not timed in the browser: ${aside.join(", ")}`);
const scenes = Object.keys(SCENES);
console.log(`speed: test scenes ${scenes.join(", ")}`);
console.log(`speed: Chromium ${browser.version()}, ${measured.length - scenes.length} Blocks and ${scenes.length} test scenes, ${RUNS} runs each, ${SIM_MS} simulated ms after ${WARM_MS} ms, at most ${SPAN_WALL_MS} wall ms. Load ${load()}`);
const rows = [];
for (let run = 0; run < RUNS; run += 1) {
  for (const block of measured) {
    const { wallMs, simMs, firstPictureMs } = await measure(block, WORKER, { maxSpanWallMs: SPAN_WALL_MS });
    rows.push({ block, msPerSimS: (wallMs / simMs) * 1000, firstPictureMs });
  }
}
console.log(`speed: load after ${load()}`);
await browser.close();
server.close();

const width = Math.max(...measured.map((id) => id.length));
const median = (values) => values[Math.floor(values.length / 2)];
for (const block of measured) {
  const matching = rows.filter((r) => r.block === block);
  const ms = matching.map((r) => r.msPerSimS).sort((a, b) => a - b);
  const fp = matching.map((r) => r.firstPictureMs).sort((a, b) => a - b);
  const rate = `${median(ms).toFixed(1)} ms per simulated s (${ms[0].toFixed(1)} to ${ms[ms.length - 1].toFixed(1)})`;
  const picture = `first picture ${median(fp).toFixed(0)} ms (${fp[0].toFixed(0)} to ${fp[fp.length - 1].toFixed(0)})`;
  console.log(`${block.padEnd(width)}  ${WORKER.label}  ${rate}, ${(1000 / median(ms)).toFixed(3)}x real time; ${picture}`);
}
