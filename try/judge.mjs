// Opens a project in the page, moves each of its things from end to end by touch on a phone and by mouse
// on a desktop, and writes down what its input did.
// usage: node judge.mjs <project folder> [folder for the result]
//
// It needs Playwright with its Chromium: `npm install playwright && npx playwright install chromium`.
import { spawnSync } from "node:child_process";
import { cpSync, createReadStream, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { basename, dirname, extname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [asked, into] = process.argv.slice(2);
if (asked === undefined) {
  console.error("usage: node judge.mjs <project folder> [folder for the result]");
  process.exit(2);
}
const here = import.meta.dirname;
const project = resolve(asked);
const out = resolve(into ?? join(project, "judged"));
async function playwright() {
  for (const from of [join(process.cwd(), "x.js"), join(here, "x.js")]) {
    for (const name of ["playwright", "@playwright/test"]) {
      try {
        const found = await import(pathToFileURL(createRequire(from).resolve(name)).href);
        return found.chromium ?? found.default.chromium;
      } catch {
        // The next place may have it.
      }
    }
  }
  console.error("Playwright is not here: npm install playwright && npx playwright install chromium");
  return process.exit(2);
}
const chromium = await playwright();
mkdirSync(out, { recursive: true });

const why = [];
const fail = (says) => why.push(says);
const checked = spawnSync(process.execPath, [join(here, "check.mjs"), project], { encoding: "utf8" });
if (checked.status !== 0) {
  const lines = checked.stderr.split("\n").filter((line) => line.startsWith("wrong: "));
  for (const line of lines) fail(`check: ${line.slice(7)}`);
  if (lines.length === 0) fail(`check: ${checked.stderr.trim()}`);
}

// A copy of the page with this project in it, so the folder of the page stays as it is.
const pack = mkdtempSync(join(tmpdir(), "things-"));
cpSync(here, pack, { recursive: true, filter: (path) => !path.includes("node_modules") });
const added = spawnSync("python3", [join(pack, "add-project.py"), project], { encoding: "utf8" });
const id = /project=(\S+)/.exec(added.stdout)?.[1];
const things = [];
const pageErrors = [];
let browser;
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json", ".glb": "model/gltf-binary", ".woff2": "font/woff2" };
const server = createServer((request, response) => {
  const path = join(pack, decodeURIComponent(new URL(request.url, "http://x").pathname));
  if (!path.startsWith(pack) || !existsSync(path) || !statSync(path).isFile()) return void response.writeHead(404).end();
  response.writeHead(200, { "Content-Type": TYPES[extname(path)] ?? "application/octet-stream" });
  createReadStream(path).pipe(response);
});

/** Reads the things as the page has them, and the value of each one's input now. */
const probe = (page) =>
  page.evaluate(() => {
    const { scene, camera } = window.orbeViewer.get();
    const { frame } = window.judge;
    const found = scene.getObjectByName("stage-things")?.userData.probe() ?? { problems: [], things: [] };
    return { problems: found.problems, things: found.things.map((each) => ({ ...each, value: frame?.[each.in]?.[each.channel] })), camera: camera.position.toArray(), scroll: window.scrollY };
  });

async function open(size, theme, touch) {
  const context = await browser.newContext({ viewport: size, hasTouch: touch, isMobile: touch, deviceScaleFactor: 1, colorScheme: theme });
  const page = await context.newPage();
  page.on("pageerror", (error) => pageErrors.push(error.message));
  page.on("console", (message) => message.type() === "error" && !/favicon/.test(message.location().url) && pageErrors.push(message.text()));
  await page.goto(`http://127.0.0.1:${server.address().port}/viewer.html?project=${id}&bare&background=${theme === "dark" ? "bench" : "paper"}`);
  await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("stage-things")?.userData.probe !== undefined || document.querySelector("[data-testid=closed]") !== null, undefined, { timeout: 40000 });
  await page.evaluate(() => {
    window.judge = { frame: null, watch: null, log: [] };
    window.trialAgent.subscribe((message) => {
      if (message.type !== "frame") return;
      const { judge } = window;
      judge.frame = message;
      if (judge.watch !== null) judge.log.push(message[judge.watch.in]?.[judge.watch.channel]);
    });
  });
  // The camera glides in.
  await page.waitForTimeout(1200);
  return page;
}

const at = (path, share) => {
  const spot = Math.max(0, Math.min(1, share)) * (path.length - 1);
  const [a, b] = [path[Math.floor(spot)], path[Math.ceil(spot)]];
  return [0, 1].map((k) => a[k] + (b[k] - a[k]) * (spot % 1));
};
const long = (path) => path.reduce((sum, [x, y], k) => (k === 0 ? 0 : sum + Math.hypot(x - path[k - 1][0], y - path[k - 1][1])), 0);

/** Takes one thing to its first end and then to its second, and returns what its input read on the way.
 * `picture` is where to save how it looks at the first end, with the finger still on it. */
async function drag(page, name, by, touch, picture) {
  const before = await probe(page);
  const thing = before.things.find((each) => each.name === name);
  const path = by === "slider" ? thing.slider : thing.way;
  const cdp = touch ? await page.context().newCDPSession(page) : null;
  const point = (type, [x, y]) => (touch ? cdp.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y, id: 1 }] }) : type === "touchStart" ? page.mouse.move(x, y).then(() => page.mouse.down()) : type === "touchEnd" ? page.mouse.up() : page.mouse.move(x, y));
  // A way with no length on the page, such as a knob's, takes a straight drag.
  const straight = long(path) < 36;
  const start = at(path, thing.share);
  const place = (share) => (straight ? [start[0] + (share - thing.share) * 175, start[1]] : at(path, share));
  const read = async () => (await probe(page)).things.find((each) => each.name === name).value;
  /** Waits until the input reads `value`, at most 3 s, and returns what it reads. */
  const settle = async (value) => {
    await page.waitForFunction(([from, channel, to, near]) => Math.abs(window.judge.frame?.[from]?.[channel] - to) <= near, [thing.in, thing.channel, value, Math.abs(thing.to - thing.from) * 0.005], { timeout: 3000 }).catch(() => {});
    return read();
  };
  await point("touchStart", start);
  await page.waitForTimeout(160);
  const ends = [];
  let values = [];
  for (const [from, to, steps] of [[thing.share, -0.02, 6], [0, 1.02, 16]]) {
    await page.evaluate((watch) => Object.assign(window.judge, { watch, log: [] }), { in: thing.in, channel: thing.channel });
    for (let k = 1; k <= steps; k += 1) {
      await point("touchMove", place(from + ((to - from) * k) / steps));
      await page.waitForTimeout(45);
    }
    if (thing.whileMoving) ends.push(await read());
    else ends.push(await settle(to < 0 ? thing.from : thing.to));
    values = await page.evaluate(() => window.judge.log);
    if (to < 0 && picture !== undefined) await page.screenshot({ path: picture });
  }
  await point("touchEnd", place(1));
  if (thing.whileMoving) await settle(0);
  else await page.waitForTimeout(250);
  const after = await probe(page);
  const same = (a, b) => a.every((value, k) => Math.abs(value - b[k]) < 0.01);
  return { by, thing, ends, values, rests: after.things.find((each) => each.name === name).value, still: same(before.camera, after.camera) && before.scroll === after.scroll };
}

/** What a run says of a thing: what is wrong, or nothing. */
function wrongIn({ thing, ends, values, rests, still }) {
  const all = [];
  const { from, to, input, whileMoving, snaps } = thing;
  const near = (a, b) => Math.abs(a - b) <= Math.max(1e-6, Math.abs(to - from) * 0.02);
  const goes = Math.max(...values, ...ends) - Math.min(...values, ...ends);
  if (goes === 0) all.push(`${input} did not change, so nothing took hold of it`);
  else if (whileMoving) {
    if (rests !== 0) all.push(`${input} stayed on after it stopped`);
  } else {
    if (!near(ends[0], from) || !near(ends[1], to)) all.push(`${input} went from ${ends[0]} to ${ends[1]}, and not from ${from} to ${to}`);
    if (values.some((value, k) => k > 0 && (value - values[k - 1]) * (to - from) < -1e-9)) all.push(`${input} went back and forth on one way`);
    if (!snaps && !(from === 0 && to === 1) && new Set(values).size < 5) all.push(`${input} jumped`);
  }
  if (!still) all.push("the view moved with it");
  return all;
}

try {
  if (id === undefined) throw new Error(`the project does not go into the page: ${(added.stderr || added.stdout).trim()}`);
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  browser = await chromium.launch({ args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
  let record;
  // One page at a time, since each draws the whole scene.
  for (const [where, size, theme, touch] of [["phone, touch", { width: 416, height: 572 }, "light", true], ["desktop, mouse", { width: 1280, height: 800 }, "dark", false]]) {
    const page = await open(size, theme, touch);
    const { problems, things: found } = await probe(page);
    if (touch) {
      await page.screenshot({ path: join(out, "1-phone.png") });
      for (const { thing, says } of problems) if (!why.some((each) => each.endsWith(says))) fail(`page: ${thing === null ? "" : `${thing}: `}${says}`);
      if (found.length === 0) fail("the page has no thing to move");
      record = new Map(found.map((each) => [each.name, { name: each.name, input: each.input, from: each.from, to: each.to, runs: [] }]));
    }
    for (const { name, slider } of found) {
      for (const by of slider === null ? ["thing"] : ["slider", "thing"]) {
        const run = await drag(page, name, by, touch, touch && record.get(name).runs.length === 0 && name === found[0].name ? join(out, "2-phone-held.png") : undefined);
        const wrong = wrongIn(run);
        record.get(name).runs.push({ where, by, read: run.ends, steps: new Set(run.values).size, grabbed: !wrong.some((says) => says.includes("took hold")), right: wrong.length === 0, wrong });
        // With a slider to hold, the thing itself may be out of reach.
        if (by === "slider" || slider === null) for (const says of wrong) fail(`${name}, ${where}: ${says}`);
      }
    }
    if (!touch) await page.screenshot({ path: join(out, "3-desktop.png") });
    await page.context().close();
  }
  things.push(...record.values());
} catch (error) {
  fail(error instanceof Error ? error.message.split("\n")[0] : String(error));
} finally {
  await browser?.close();
  server.close();
  rmSync(pack, { recursive: true, force: true });
}
for (const error of new Set(pageErrors)) fail(`page error: ${error}`);
const overlaps = why.some((says) => /stands inside|goes below the bench/.test(says));
const file = existsSync(join(project, "things.jsonc")) ? readFileSync(join(project, "things.jsonc"), "utf8") : "";
const result = { project: basename(statSync(project).isDirectory() ? project : dirname(project)), right: why.length === 0, lines: file.split("\n").filter((line) => line.trim() !== "" && !line.trim().startsWith("//")).length, overlaps, pageErrors: [...new Set(pageErrors)], things, why };
writeFileSync(join(out, "judged.json"), `${JSON.stringify(result, null, 2)}\n`);
for (const { name, input, runs } of things) for (const { where, by, read, right } of runs) console.log(`${right ? "right" : "wrong"}  ${name} by its ${by === "thing" ? "own" : by} (${where}): ${input} read ${read.join(" to ")}`);
for (const says of why) console.log(`wrong: ${says}`);
console.log(`${result.right ? "RIGHT" : "WRONG"} ${result.project}. Pictures and judged.json are in ${out}`);
process.exit(result.right ? 0 : 1);
