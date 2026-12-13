// Times every Block of a registry build, and each test scene SCENES names, in the package's
// worker.js, in headless Chromium, and fails when a Worker median misses its play-rate bar or
// first-picture budget. Each run is one row, and the report is made from rows. A Worker run is the
// page's dedicated Worker, unthrottled.
// A main-thread run imports the same worker.js on the page under Chrome's 4x CPU throttle, which
// does not reach a Worker, and prints an ALARM line below 1.25x without failing the run. Runs are
// interleaved: run 1 of every Block and mode, then run 2. docs/wasm.md#speed says more.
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

/** Where a run plays, how hard the CPU is throttled, and the real-time factor its median checks.
 * A gated mode fails the run below its bar; an alarm mode prints ALARM without failing. */
const MODES = {
  worker: { label: "Worker 1x", where: "worker", throttle: 1, bar: 1.5, gate: true },
  main4x: { label: "main thread 4x", where: "main", throttle: 4, bar: 1.25, gate: false },
};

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
// An ESP32-S3 Block (`devkitc-*`) is not timed and not held to the AVR bar, because it is not real
// time. Every AVR Block runs so its rate and first-picture time are measured and printed. An entry
// here waives only the bar it names, either until speed work fixes it or as a lasting `rate` entry
// for a switched power stage that plays in slow motion in the browser.
// - `rate` waives the Worker play-rate bar. Worker 1x runs with a wall-time cap on the timed span
//   so slow Blocks still report their rate and check first-picture without timing out. Main thread
//   4x is skipped because the Block is below its Worker bar.
// - `firstPicture` waives the Worker first-picture budget (5 s).
const EXEMPT = {
  "nano-buzzer": {
    rate: "2026-12-12: a switched stage. Its transistor switches at once after the first edges, but the session reads the buzzer's pitch every 20 us, and those reads keep the Worker at about 1.46x real time, just under the bar",
  },
  "nano-dc-motor-mosfet": {
    rate: "2026-12-09: the motor and its MOSFET run on full physics; the switch shortcut does not apply to a motor circuit. A switched power stage: the motor's 490 Hz PWM through a MOSFET and a flyback diode runs about 0.094x real time natively and under 0.02x in the Worker, and the capped window, which holds only the full-duty start, reads about 0.36x",
  },
  "nano-lcd1602": {
    rate: "the stock HelloWorld rewrites the LCD with no delay, tens of thousands of pin edges a second, and runs about 1.1x real time",
  },
  "nano-max7219-scroll": {
    rate: "MD_Parola scrolling over hardware SPI runs about 36 simulated ms per wall second natively, about 28x slower than real time",
  },
  "nano-neopixel-ring": {
    rate: "bit-banging 16 WS2812B pixels at 800 kHz runs about 0.88x real time in the Worker and 0.22x on the main thread at 4x throttle",
  },
  "nano-oled": {
    rate: "the startup I2C framebuffer transfer runs past the 200 ms warm-up to 232 ms while coupled to the 10 uF reset RC on the 3.3 V rail, so the 2 s timed window runs about 1.07x real time in the Worker and 0.26x on the main thread at 4x throttle",
  },
};
for (const id of Object.keys(EXEMPT)) {
  if (!ids.includes(id)) {
    console.error(`speed: EXEMPT names ${id}, which is not in the registry`);
    process.exit(2);
  }
}
const measured = ids.filter((id) => !id.startsWith("devkitc-"));
const modesFor = (id) =>
  EXEMPT[id]?.rate === undefined && SCENES[id] === undefined ? Object.entries(MODES) : [["worker", MODES.worker]];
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
  const mode = MODES.main4x;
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
if (aside.length > 0) console.log(`speed: not timed: ${aside.join(", ")}`);
const rateExemptIds = measured.filter((id) => EXEMPT[id]?.rate !== undefined);
if (rateExemptIds.length > 0) {
  console.log(`speed: exempt from play-rate bar: ${rateExemptIds.map((id) => `${id} (${EXEMPT[id].rate})`).join(", ")}`);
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
    const maxSpanWallMs = EXEMPT[block]?.rate === undefined ? null : EXEMPT_SPAN_WALL_MS;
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
    return { block, how: { ...how, bar }, median, min: ms[0], max: ms[ms.length - 1], x: 1000 / median, firstPicture };
  }),
);
const width = Math.max(...measured.map((id) => id.length));
const labelWidth = Math.max(...Object.values(MODES).map((how) => how.label.length));
let failedRate = 0;
let failedFirstPicture = 0;
let alarmed = 0;
for (const c of cells) {
  const rateExempt = EXEMPT[c.block]?.rate !== undefined;
  const rateUnder = !rateExempt && c.x < c.how.bar;
  const ratePass = !c.how.gate || !rateUnder;
  const rateAlarm = !c.how.gate && rateUnder;
  if (!ratePass) failedRate += 1;
  if (rateAlarm) alarmed += 1;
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
  const pass = ratePass && fpPass;
  const status = !pass ? "FAIL " : rateAlarm ? "ALARM" : "ok   ";
  const ms = `${c.median.toFixed(1)} ms per simulated s (${c.min.toFixed(1)} to ${c.max.toFixed(1)})`;
  const rateStatus = rateExempt
    ? "exempt"
    : c.how.gate
      ? `bar ${c.how.bar}x`
      : `alarm ${c.how.bar}x`;
  console.log(`${status} ${c.block.padEnd(width)}  ${c.how.label.padEnd(labelWidth)}  ${ms}, ${c.x.toFixed(2)}x real time, ${rateStatus}${fpText}`);
}
const rateChecked = cells.filter((c) => c.how.gate && EXEMPT[c.block]?.rate === undefined).length;
const alarmChecked = cells.filter((c) => !c.how.gate && EXEMPT[c.block]?.rate === undefined).length;
const fpChecked = measured.filter((id) => EXEMPT[id]?.firstPicture === undefined).length;
const failures = [];
if (failedRate > 0) failures.push(`${failedRate} of ${rateChecked} Worker medians miss their bar`);
if (failedFirstPicture > 0) failures.push(`${failedFirstPicture} of ${fpChecked} first-picture medians exceed ${FIRST_PICTURE_BUDGET_MS} ms`);
const alarmNote = alarmed > 0 ? ` (${alarmed} of ${alarmChecked} main-thread 4x medians under ${MODES.main4x.bar}x alarm)` : "";
console.log(failures.length === 0 ? `speed: every Block keeps up${alarmNote}` : `speed: ${failures.join("; ")}${alarmNote}`);
process.exit(failures.length === 0 ? 0 : 1);
