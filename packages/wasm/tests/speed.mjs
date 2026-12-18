// Times every AVR Block of a registry build, and each test scene SCENES names, in the package's
// worker.js, in headless Chromium, and fails when a Worker median misses its play-rate bar or
// first-picture budget. Each run is one row, and the report is made from rows. A Worker run is the
// page's dedicated Worker, unthrottled.
// An EXEMPT entry with since, floor and why is not held to the Worker 1.5x bar. The check fails
// when its median is more than 20% below that floor. An entry with only firstPicture waives the
// 5 s budget, needs no floor, and stays on the 1.5x bar. knob-dial also runs on the page's main thread
// under Chrome's 4x CPU throttle, which does not reach a Worker, and fails more than 20% below its
// own floor. That thread used to be timed for every AVR Block, and a median under 1.25x printed an
// alarm without failing. The alarm watched play rate on the page thread. knob-dial was the Block
// under the line. Runs are interleaved: run 1 of every Block and mode, then run 2.
// docs/wasm.md#speed says more.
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
const EXEMPT_SPAN_WALL_MS = 2000;
const FIRST_PICTURE_BUDGET_MS = 5000;
const PROFILE_TOP = 15;
const PROFILE_INTERVAL_US = 100;

/** A median more than 20% below its stored floor fails. Exactly 20% below still passes. */
const FLOOR_KEEP = 0.8;

/** Dedicated Worker, unthrottled. A Block with no floor exemption fails below `bar`. */
const WORKER = { label: "Worker 1x", where: "worker", throttle: 1, bar: 1.5 };

/** The page's main thread under Chrome's 4x CPU throttle. The throttle does not reach a Worker.
 * `--profile` samples this thread. PAGE names the Blocks the check holds to a floor here. */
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
// replaced by the file named, here in tests/speed, and the parts of the Blocks named added. Its
// Worker run is held to its own `bar` instead of the Worker bar, and it has no main-thread run.
// - uno-lcd1602 is nano-lcd1602's sketch on an Uno. Each of the LCD's pin edges loads the 5 V rail,
//   which USB feeds through Q1. While Q1's capacitance sat on that rail, the steps after each edge
//   crept through its 15 ps mode and the scene played about 0.08x. With Q1's on-resistance in its
//   place it plays about 0.83x, where nano-lcd1602 plays about 0.95x.
const SCENES = {
  "uno-lcd1602": { block: "nano-lcd1602", scene: "uno-lcd1602.jsonc", parts: ["uno-button-led"], bar: 0.5 },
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
// An ESP32-S3 Block (`devkitc-*`) is not timed here and not held to the Worker bar, because it is
// not real time. scripts/run-hashes.sh --time times every Block, these included, and fails more
// than 20% below its native floor. Every AVR Block runs here so its Worker rate and first-picture
// time are measured and printed.
// An EXEMPT entry with `since`, `floor` and `why` waives the Worker 1.5x bar. `floor` is the
// Worker real-time factor, the median of 5 runs, measured on 2026-12-14, nano-buzzer's on
// 2026-12-17 and nano-oled-sh1106's on 2026-12-18. `since` is the day the exemption was set, and
// `why` is why the 1.5x bar does not hold. The check fails when the median is more than 20% below
// `floor`. That Worker run uses a wall-time cap on the timed span so a slow Block still reports its
// rate and checks first-picture without timing out.
// - `firstPicture` alone waives only the Worker first-picture budget (5 s). It needs no floor, and
//   the Block stays on the 1.5x bar. That run has no wall-time cap.
// PAGE is timed on the main thread at 4x as well as in the Worker. The Worker run keeps the 1.5x
// bar. The main-thread floor was measured on 2026-12-14, and that run fails more than 20% below it.
const EXEMPT = {
  "nano-buzzer": {
    since: "2026-12-17",
    floor: 0.206,
    why: "a 2N2222 switches the buzzer coil at the note's rate, and every edge is solved in full with no shortcut",
  },
  "nano-dc-motor-mosfet": {
    since: "2026-12-09",
    floor: 0.359,
    why: "switched power stage: 490 Hz PWM through a MOSFET and a flyback diode",
  },
  "nano-lcd1602": {
    since: "2026-11-27",
    floor: 0.953,
    why: "HelloWorld rewrites the LCD with no delay, tens of thousands of pin edges a second",
  },
  "nano-max7219-scroll": {
    since: "2026-11-27",
    floor: 0.027,
    why: "MD_Parola scrolling over hardware SPI",
  },
  "nano-neopixel-ring": {
    since: "2026-11-27",
    floor: 1.19,
    why: "bit-banging 16 WS2812B pixels at 800 kHz",
  },
  "nano-oled": {
    since: "2026-11-25",
    floor: 1.92,
    why: "startup I2C framebuffer transfer stays coupled to the reset RC on the 3.3 V rail",
  },
  "nano-oled-sh1106": {
    since: "2026-12-18",
    floor: 1.078,
    why: "the sketch turns off the Nano's pull-ups so the module's 3.3 V pull-ups hold the I2C bus, which halves its rate",
  },
};
const PAGE = {
  "knob-dial": {
    since: "2026-12-14",
    floor: 1.013,
    why: "LVGL dial on the round screen, on the page thread at 4x CPU throttle",
  },
};
function checkFloor(table, id, entry) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(entry.since)) {
    console.error(`speed: ${table} ${id} needs since as YYYY-MM-DD`);
    process.exit(2);
  }
  if (typeof entry.floor !== "number" || !(entry.floor > 0) || !Number.isFinite(entry.floor)) {
    console.error(`speed: ${table} ${id} needs a floor above 0`);
    process.exit(2);
  }
  if (typeof entry.why !== "string" || entry.why.length === 0 || entry.why.includes("\n")) {
    console.error(`speed: ${table} ${id} needs a one-line reason`);
    process.exit(2);
  }
}
/** A floor lifts the Worker 1.5x bar. A firstPicture string alone does not. */
function exemptFloor(entry) {
  return typeof entry?.floor === "number" ? entry.floor : undefined;
}
function checkExempt(id, entry) {
  for (const key of Object.keys(entry)) {
    if (key !== "firstPicture" && key !== "since" && key !== "floor" && key !== "why") {
      console.error(`speed: EXEMPT ${id} has unknown field ${key}`);
      process.exit(2);
    }
  }
  const hasPicture = entry.firstPicture !== undefined;
  const liftsBar = entry.since !== undefined || entry.floor !== undefined || entry.why !== undefined;
  if (!hasPicture && !liftsBar) {
    console.error(`speed: EXEMPT ${id} needs since, floor and why, or a firstPicture reason`);
    process.exit(2);
  }
  if (hasPicture && (typeof entry.firstPicture !== "string" || entry.firstPicture.length === 0 || entry.firstPicture.includes("\n"))) {
    console.error(`speed: EXEMPT ${id} needs a one-line firstPicture reason`);
    process.exit(2);
  }
  if (liftsBar) checkFloor("EXEMPT", id, entry);
}
for (const id of Object.keys(EXEMPT)) {
  if (!ids.includes(id)) {
    console.error(`speed: EXEMPT names ${id}, which is not in the registry`);
    process.exit(2);
  }
  checkExempt(id, EXEMPT[id]);
}
const measured = ids.filter((id) => !id.startsWith("devkitc-"));
for (const id of Object.keys(PAGE)) {
  if (!measured.includes(id)) {
    console.error(`speed: PAGE names ${id}, which is not timed in the browser`);
    process.exit(2);
  }
  checkFloor("PAGE", id, PAGE[id]);
}
const modesFor = (id) =>
  SCENES[id] === undefined && PAGE[id] !== undefined ? [["worker", WORKER], ["main", MAIN]] : [["worker", WORKER]];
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
for (const id of Object.keys(EXEMPT)) {
  const entry = EXEMPT[id];
  if (exemptFloor(entry) === undefined) continue;
  console.log(`speed: ${id} exempt from Worker ${WORKER.bar}x since ${entry.since}, floor ${entry.floor}x (${entry.why})`);
}
for (const id of Object.keys(PAGE)) {
  const entry = PAGE[id];
  console.log(`speed: ${id} main thread 4x floor ${entry.floor}x since ${entry.since} (${entry.why})`);
}
const firstPictureExempt = measured.filter((id) => EXEMPT[id]?.firstPicture !== undefined);
if (firstPictureExempt.length > 0) {
  console.log(`speed: exempt from first-picture budget: ${firstPictureExempt.map((id) => `${id} (${EXEMPT[id].firstPicture})`).join(", ")}`);
}
const scenes = Object.keys(SCENES);
console.log(`speed: test scenes ${scenes.map((id) => `${id} (Worker bar ${SCENES[id].bar}x)`).join(", ")}`);
console.log(`speed: Chromium ${browser.version()}, ${measured.length - scenes.length} Blocks and ${scenes.length} test scenes, ${RUNS} runs each, ${SIM_MS} simulated ms after ${WARM_MS} ms. Load ${load()}`);
const rows = [];
for (let run = 0; run < RUNS; run += 1) {
  for (const block of measured) {
    const maxSpanWallMs = exemptFloor(EXEMPT[block]) === undefined ? null : EXEMPT_SPAN_WALL_MS;
    for (const [mode, how] of modesFor(block)) {
      const { wallMs, simMs, firstPictureMs } = await measure(block, how, { maxSpanWallMs });
      rows.push({ block, mode, run, msPerSimS: (wallMs / simMs) * 1000, firstPictureMs });
    }
  }
}
console.log(`speed: load after ${load()}`);
await browser.close();
server.close();

/** Wall ms per simulated s of each (Block, mode), its real-time factor at the median, and for
 * Worker runs the wall ms from start to first picture. */
const cells = measured.flatMap((block) =>
  modesFor(block).map(([mode, how]) => {
    const matching = rows.filter((r) => r.block === block && r.mode === mode);
    const ms = matching.map((r) => r.msPerSimS).sort((a, b) => a - b);
    const median = ms[Math.floor(ms.length / 2)];
    let firstPicture = null;
    if (how.where === "worker") {
      const fp = matching.map((r) => r.firstPictureMs).sort((a, b) => a - b);
      firstPicture = { median: fp[Math.floor(fp.length / 2)], min: fp[0], max: fp[fp.length - 1] };
    }
    const own = SCENES[block]?.bar;
    const bar = own ?? how.bar;
    return { block, mode, how: { ...how, bar }, median, min: ms[0], max: ms[ms.length - 1], x: 1000 / median, firstPicture };
  }),
);
const width = Math.max(...measured.map((id) => id.length));
const labelWidth = Math.max(WORKER.label.length, MAIN.label.length);
let failedRate = 0;
let failedFirstPicture = 0;
for (const c of cells) {
  const entry = c.mode === "main" ? PAGE[c.block] : EXEMPT[c.block];
  const usesFloor = exemptFloor(entry) !== undefined && (c.mode === "main" || c.mode === "worker");
  const floorLine = usesFloor ? entry.floor * FLOOR_KEEP : null;
  const rateUnder = usesFloor ? c.x < floorLine : c.x < c.how.bar;
  if (rateUnder) failedRate += 1;
  let fpPass = true;
  let fpText = "";
  if (c.firstPicture !== null) {
    const exempt = EXEMPT[c.block]?.firstPicture !== undefined;
    fpPass = exempt || c.firstPicture.median <= FIRST_PICTURE_BUDGET_MS;
    if (!fpPass) failedFirstPicture += 1;
    const fpRange = `${c.firstPicture.median.toFixed(0)} ms (${c.firstPicture.min.toFixed(0)} to ${c.firstPicture.max.toFixed(0)})`;
    const fpStatus = exempt ? "exempt" : `budget ${FIRST_PICTURE_BUDGET_MS} ms${fpPass ? "" : " FAIL"}`;
    fpText = `; first picture ${fpRange}, ${fpStatus}`;
  }
  const pass = !rateUnder && fpPass;
  const status = pass ? "ok   " : "FAIL ";
  const ms = `${c.median.toFixed(1)} ms per simulated s (${c.min.toFixed(1)} to ${c.max.toFixed(1)})`;
  const rateStatus = usesFloor
    ? `floor ${entry.floor}x since ${entry.since}${rateUnder ? ` FAIL under ${floorLine.toFixed(3)}x` : ""}`
    : `bar ${c.how.bar}x`;
  console.log(`${status} ${c.block.padEnd(width)}  ${c.how.label.padEnd(labelWidth)}  ${ms}, ${c.x.toFixed(3)}x real time, ${rateStatus}${fpText}`);
}
const fpChecked = measured.filter((id) => EXEMPT[id]?.firstPicture === undefined).length;
const failures = [];
if (failedRate > 0) failures.push(`${failedRate} of ${cells.length} medians miss their bar`);
if (failedFirstPicture > 0) failures.push(`${failedFirstPicture} of ${fpChecked} first-picture medians exceed ${FIRST_PICTURE_BUDGET_MS} ms`);
console.log(failures.length === 0 ? "speed: every Block keeps up" : `speed: ${failures.join("; ")}`);
process.exit(failures.length === 0 ? 0 : 1);
