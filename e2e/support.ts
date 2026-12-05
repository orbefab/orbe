import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { test as base, expect, chromium, firefox, webkit, type Page } from "@playwright/test";
import { compareVersions } from "../packages/viewer/src/registry";

export { compareVersions, expect };
// Playwright compiles this file as CommonJS, because the root package has no "type": "module".
export const REPO = resolve(__dirname, "..");
export const HEADED_SESSION = join(REPO, ".scratch/headed/session.json");
export const LAUNCH_ARGS = ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"];

/** The registry this site build serves. `orbe search` reads the same folder. */
export function registryDir(): string {
  const spec = process.env.ORBE_REGISTRY;
  if (spec !== undefined && spec.startsWith("file://")) {
    const path = fileURLToPath(spec);
    return path.slice(0, path.lastIndexOf("/"));
  }
  return join(REPO, ".scratch/site/registry");
}

/** Part or Block ids the registry serves, one per name. An id that is only in the repo is absent. */
export function registryIds(type: "part" | "block"): string[] {
  const index = join(registryDir(), "index.json");
  const body = JSON.parse(readFileSync(index, "utf8")) as {
    items: { name: string; type: string; version: string }[];
  };
  const best = new Map<string, string>();
  for (const row of body.items) {
    if (row.type !== type) continue;
    const had = best.get(row.name);
    if (had === undefined || compareVersions(had, row.version) < 0) best.set(row.name, row.version);
  }
  return [...best.keys()].sort();
}

const MISSING = [
  "This check installs no browser. Set ORBE_CHROMIUM to a Chromium or Chrome binary,",
  "or install the one Playwright 1.64.1 expects with `pnpm exec playwright install chromium`.",
];

export function chromiumPath(): string {
  let executable = process.env.ORBE_CHROMIUM;
  if (executable === undefined || executable === "") {
    try {
      executable = chromium.executablePath();
    } catch {
      executable = "~/.cache/ms-playwright";
    }
  }
  if (!existsSync(executable)) {
    console.error(`No Chromium at ${executable}.`);
    console.error(MISSING[0]);
    console.error(MISSING[1]);
    process.exit(2);
  }
  return executable;
}

const ENGINES_FIX = [
  "This check installs no browser. Install the Firefox and WebKit Playwright 1.64.1 expects with `pnpm exec playwright install firefox webkit`.",
  "On Ubuntu, a missing system library needs `sudo pnpm exec playwright install-deps firefox webkit`.",
];

function enginesStop(intro: string): never {
  console.error(intro);
  for (const line of ENGINES_FIX) console.error(line);
  process.exit(2);
}

export function bundledBrowser(label: "Firefox" | "WebKit", install: "firefox" | "webkit"): string {
  let executable: string;
  try {
    executable = install === "firefox" ? firefox.executablePath() : webkit.executablePath();
  } catch {
    executable = "~/.cache/ms-playwright";
  }
  if (!existsSync(executable)) enginesStop(`No ${label} at ${executable}.`);
  return executable;
}

// A missing system library makes Playwright exit 1 with its own install-deps line, which names
// neither browser. Launching here turns that into the same exit 2 as a missing Chromium.
const LIBRARY_MISSING = /Host system is missing dependencies|Missing libraries:|cannot open shared object file|error while loading shared libraries|Missing system dependencies/i;

export function enginesLaunch(label: "Firefox" | "WebKit", executablePath: string): void {
  const browser = label === "Firefox" ? "firefox" : "webkit";
  const script = `const { ${browser}: browserType } = require("@playwright/test");
browserType.launch({ executablePath: process.argv[1], headless: true }).then((browser) => browser.close()).catch((error) => {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
});`;
  try {
    execFileSync(process.execPath, ["-e", script, executablePath], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
      timeout: 30_000,
      env: { ...process.env, FORCE_COLOR: "0", NO_COLOR: "1" },
    });
  } catch (error) {
    const failed = error as { stdout?: string; stderr?: string; message?: string };
    const text = `${failed.stdout ?? ""}\n${failed.stderr ?? ""}`;
    if (LIBRARY_MISSING.test(text)) enginesStop(`${label} at ${executablePath} cannot start. A system library is missing.`);
    console.error(text.trim() || failed.message);
    process.exit(1);
  }
}

export function rendersDir(): string | undefined {
  const dir = process.env.ORBE_RENDERS;
  return dir === undefined || dir === "" ? undefined : dir;
}

export async function shot(page: Page, name: string): Promise<void> {
  const dir = rendersDir();
  if (dir === undefined) return;
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `${name}.png`) });
}

type Host = { base: string; name: string };

export const test = base.extend<{}, { host: Host }>({
  host: [
    async ({}, use, workerInfo) => {
      await use({
        base: String(workerInfo.project.use.baseURL ?? ""),
        name: workerInfo.project.name,
      });
    },
    { scope: "worker" },
  ],
});

declare global {
  interface Window {
    orbeViewer?: { get(): any };
    orbeTrack?: {
      workers: { terminated: boolean; created: number }[];
      created: string[];
      revoked: Set<string>;
    };
    orbeGlowSpan?: { min: number; max: number };
    orbeGlowTimer?: number;
    orbeTurnSpan?: { min: number; max: number };
    lastPointer?: number;
  }
}

export function collectLogs(page: Page, mode: "all" | "errors"): string[] {
  const logs: string[] = [];
  if (mode === "errors") {
    page.on("pageerror", (error) => logs.push(error.message));
    page.on("console", (message) => {
      if (message.type() === "error") logs.push(message.text());
    });
    return logs;
  }
  page.on("console", (message) => logs.push(message.text()));
  page.on("pageerror", (error) => logs.push(`pageerror: ${error.message}`));
  return logs;
}

export function pointOn(page: Page, ref: string, node?: string, canvas = false): Promise<{ x: number; y: number }> {
  return page.evaluate(
    ([ref, node, canvas]) => {
      const { scene, camera, size } = window.orbeViewer.get();
      const group = scene.getObjectByName(ref);
      // An omitted node is the group itself. Callers pass "" for that.
      const object = node === "" ? group : group?.getObjectByName(node);
      if (object === undefined) throw new Error(`no ${ref} ${node}`);
      let box;
      object.traverse((mesh) => {
        if (!mesh.isMesh) return;
        mesh.geometry.computeBoundingBox();
        const own = mesh.geometry.boundingBox.clone().applyMatrix4(mesh.matrixWorld);
        box = box === undefined ? own : box.union(own);
      });
      const at = box.getCenter(box.min.clone()).project(camera);
      const origin = canvas ? document.querySelector("canvas").getBoundingClientRect() : { left: 0, top: 0 };
      return { x: origin.left + ((at.x + 1) / 2) * size.width, y: origin.top + ((1 - at.y) / 2) * size.height };
    },
    [ref, node ?? "", canvas] as const,
  );
}

export function textOf(page: Page, id: string): Promise<string | null> {
  return page.evaluate((id) => document.querySelector(`[data-testid="${id}"]`)?.textContent ?? null, id);
}

export function waitState(page: Page, state: string): Promise<unknown> {
  return page.waitForFunction(
    (state) => document.querySelector('[data-testid="state"]')?.textContent === state,
    state,
    { timeout: 10_000 },
  );
}

export function ledGlow(page: Page, ref = "@led1"): Promise<number> {
  return page.evaluate(
    (ref) => window.orbeViewer.get().scene.getObjectByName(ref).getObjectByName("body").material.emissiveIntensity,
    ref,
  );
}

export function waitGlow(page: Page, above: boolean, ref = "@led1"): Promise<unknown> {
  return page.waitForFunction(
    ({ above, ref }) => {
      const glow = window.orbeViewer.get().scene.getObjectByName(ref).getObjectByName("body").material.emissiveIntensity;
      return above ? glow > 0.5 : glow < 0.05;
    },
    { above, ref },
    { timeout: 10_000 },
  );
}

export interface OrbeEnvelope {
  ok: boolean;
  state?: string;
  t_ps?: number;
  error?: { code?: string; message?: string; hint?: string };
  data?: { url?: string; value?: { i: number; on: boolean; [key: string]: unknown }; parts?: { id: string }[] };
}

export function orbeJson(binary: string, args: string[], env: NodeJS.ProcessEnv = process.env): OrbeEnvelope {
  try {
    return JSON.parse(execFileSync(binary, [...args, "--json"], { cwd: REPO, env, encoding: "utf8" }));
  } catch (error) {
    // A refused command exits non-zero and still prints the envelope.
    const stdout = (error as { stdout?: unknown }).stdout;
    if (typeof stdout === "string" && stdout.startsWith("{")) return JSON.parse(stdout);
    throw error;
  }
}

export function headedSession(): { ok: boolean; url: string | null; error: unknown; state?: string; runtime: string } {
  return JSON.parse(readFileSync(HEADED_SESSION, "utf8"));
}

export type BlockKind = "battery" | "button" | "digit" | "ds18b20" | "encoder" | "fade" | "joystick" | "keypad" | "knob" | "lcd" | "light" | "matrix" | "mpu6050" | "network" | "pir" | "pixels" | "relay" | "rgb" | "rgbled" | "ring" | "screen" | "serial" | "servo" | "shift" | "temperature" | "tmp36" | "tone" | "ultrasonic";

export interface RepoBlock {
  id: string;
  kind: BlockKind;
}

/** Blocks under `blocks/`. A scene this cannot classify fails the check. */
export function repoBlocks(): RepoBlock[] {
  const root = join(REPO, "blocks");
  const ids = readdirSync(root)
    .filter((id) => existsSync(join(root, id, "block.jsonc")))
    .sort();
  if (ids.length === 0) throw new Error("blocks/ has no Block");
  return ids.map((id) => ({
    id,
    kind: blockKind(readFileSync(join(root, id, "scene.jsonc"), "utf8"), id),
  }));
}

export function blockKind(scene: string, id: string): BlockKind {
  const code = scene
    .split("\n")
    .map((line) => line.replace(/\/\/.*$/, ""))
    .join("\n");
  if (/^  "network"\s*:/m.test(code)) return "network";
  if (/"type"\s*:\s*"relay-module-1ch"/.test(code)) return "relay";
  if (/"type"\s*:\s*"display-7seg-cc"/.test(code) || /"type"\s*:\s*"display-7seg-ca"/.test(code)) return "digit";
  if (/"type"\s*:\s*"servo-sg90"/.test(code)) return "servo";
  if (/"type"\s*:\s*"battery-9v"/.test(code)) return "battery";
  if (/"type"\s*:\s*"thermistor-ntc-10k"/.test(code)) return "temperature";
  if (/"type"\s*:\s*"tmp36"/.test(code)) return "tmp36";
  if (/"type"\s*:\s*"neopixel-ring-16"/.test(code)) return "ring";
  if (/"type"\s*:\s*"neopixel-stick-8"/.test(code)) return "pixels";
  if (/"type"\s*:\s*"joystick-ky023"/.test(code)) return "joystick";
  if (/"type"\s*:\s*"ky-040"/.test(code)) return "encoder";
  if (/"type"\s*:\s*"keypad-4x4"/.test(code)) return "keypad";
  if (/"type"\s*:\s*"led-5mm-rgb-cc"/.test(code) || /"type"\s*:\s*"led-5mm-rgb-ca"/.test(code)) return "rgbled";
  if (/"type"\s*:\s*"oled-ssd1306-128x64"/.test(code)) return "screen";
  if (/"type"\s*:\s*"lcd1602(-i2c)?"/.test(code)) return "lcd";
  if (/"type"\s*:\s*"max7219-matrix-8x8"/.test(code) || /"type"\s*:\s*"max7219-matrix-4in1"/.test(code)) return "matrix";
  if (/"type"\s*:\s*"hc595-dip16"/.test(code)) return "shift";
  if (/"type"\s*:\s*"gy-bmp280"/.test(code)) return "serial";
  if (/"type"\s*:\s*"gy-521"/.test(code)) return "mpu6050";
  if (/"type"\s*:\s*"ds18b20"/.test(code)) return "ds18b20";
  if (/"type"\s*:\s*"hc-sr04"/.test(code)) return "ultrasonic";
  if (/"type"\s*:\s*"hc-sr501"/.test(code)) return "pir";
  if (/"type"\s*:\s*"esp32s3-devkitc-1"/.test(code)) return "rgb";
  if (/"type"\s*:\s*"jc3636k718"/.test(code)) return "knob";
  if (/"world"\s*:\s*\{[^}]*"light"\s*:/.test(code)) return "light";
  if (/"btn1"\s*:/.test(code)) return "button";
  if (/"type"\s*:\s*"buzzer-12mm"/.test(code)) return "tone";
  if (/"led1"\s*:/.test(code)) return "fade";
  throw new Error(
    `${id} names no button, no fading LED, no light, no pixel stick, no screen, no LCD, no LED matrix, no 7-segment display, no relay module, no 74HC595, no buzzer, no DevKitC-1, no JC3636K718, no servo, no serial sensor, no DS18B20, no HC-SR04, no PIR sensor, no GY-521, no rotary encoder and no network`,
  );
}

const READY_NODES: Record<BlockKind, readonly (readonly [string, string?])[]> = {
  battery: [["@led1", "body"], ["@btn1", "stem"]],
  button: [["@led1", "body"], ["@btn1", "stem"]],
  digit: [["@disp", "seg-a"]],
  ds18b20: [["@s1"], ["@s2"]],
  encoder: [["@enc.encoder", "shaft"], ["@enc.sw", "plunger"]],
  fade: [["@led1", "body"]],
  joystick: [["@joy.sw", "plunger"], ["@joy.x", "rotor"]],
  keypad: [["@pad.k1", "cap"], ["@pad.k5", "cap"], ["@pad.khash", "cap"]],
  knob: [["@knob.lcd", "glass"], ["@knob.px1", "lens"], ["@knob.px12", "lens"]],
  lcd: [["@lcd.display", "glass"]],
  light: [["@led1", "body"]],
  matrix: [["@matrix", "glass"]],
  mpu6050: [["@imu.led", "body"]],
  network: [["@board.led", "lens"]],
  pir: [["@led1", "body"]],
  pixels: [["@stick.px1", "lens"]],
  relay: [["@relay.led", "body"], ["@led1", "body"]],
  rgb: [["@board.led", "lens"], ["@btn1", "stem"]],
  rgbled: [["@rgb", "die-red"], ["@rgb", "die-green"], ["@rgb", "die-blue"]],
  ring: [["@ring.px1", "lens"], ["@ring.px16", "lens"]],
  screen: [["@oled.display", "glass"]],
  serial: [["@board.led", "lens"]],
  servo: [["@servo", "horn"]],
  shift: [["@led1", "body"]],
  temperature: [["@led1", "body"]],
  tmp36: [["@tmp"]],
  tone: [["@bz1"]],
  ultrasonic: [["@us"]],
};

/** Waits until the viewer has built the 3D nodes this Block kind drives. */
export function waitBlockReady(page: Page, kind: BlockKind, timeout = 120_000): Promise<unknown> {
  return page.waitForFunction(
    (checks) => {
      const scene = window.orbeViewer?.get().scene;
      return checks.every(([ref, node]) => {
        const group = scene?.getObjectByName(ref);
        return (node === undefined ? group : group?.getObjectByName(node)) !== undefined;
      });
    },
    READY_NODES[kind],
    { timeout },
  );
}

export async function simulatedSeconds(page: Page): Promise<number> {
  const text = await textOf(page, "time");
  const time = Number(text?.match(/t = ([0-9.]+) s/)?.[1]);
  if (!Number.isFinite(time)) throw new Error(`no simulated time in ${text}`);
  return time;
}

export function waitSimulatedPast(page: Page, seconds: number, timeout = 30_000): Promise<unknown> {
  return page.waitForFunction(
    (seconds) => {
      const text = document.querySelector('[data-testid="time"]')?.textContent ?? "";
      const time = Number(text.match(/t = ([0-9.]+) s/)?.[1]);
      return Number.isFinite(time) && time > seconds;
    },
    seconds,
    { timeout },
  );
}

const SERIAL = '[data-testid="serial"]';

/** The readings a Serial block prints. That text is what the page shows for it. */
export async function showSerial(page: Page, block: RepoBlock): Promise<void> {
  const start = await simulatedSeconds(page);
  await waitSimulatedPast(page, Math.max(0.05, start));
  const strip = page.locator(SERIAL);
  await expect(strip, `${block.id} temperature`).toContainText(/Temperature = \d+\.\d+/, { timeout: 30_000 });
  await expect(strip, `${block.id} pressure`).toContainText(/Pressure = \d+\.\d+ Pa/, { timeout: 30_000 });
  expect(await simulatedSeconds(page), `${block.id} time`).toBeGreaterThan(0.05);
}

/** Whether the page shows the world panel for this Block, because its scene reads the world. */
export function showsWorld(block: RepoBlock): boolean {
  if (block.kind === "network") {
    return /"type"\s*:\s*"gy-bmp280"/.test(readFileSync(join(REPO, "blocks", block.id, "scene.jsonc"), "utf8"));
  }
  return block.kind === "light" || block.kind === "serial" || block.kind === "temperature" || block.kind === "tmp36" || block.kind === "ds18b20" || block.kind === "mpu6050";
}

// What a Wi-Fi Block's sketch prints once it has used the network: a POST's status, the relay
// state it took from MQTT, or the date SNTP set.
const NETWORK_DONE = /POST 201|relay off|2026-03-14 09:26/;
const NETWORK_WAIT_MS = 150_000;

/** A Wi-Fi Block: the sketch prints the address DHCP gave it, then what it did on the network. */
async function showNetwork(page: Page, block: RepoBlock, shotName: string | null): Promise<void> {
  const strip = page.locator(SERIAL);
  await expect(strip, `${block.id} lease`).toContainText("192.168.1.100", { timeout: NETWORK_WAIT_MS });
  await expect(strip, `${block.id} network`).toContainText(NETWORK_DONE, { timeout: NETWORK_WAIT_MS });
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
}

const LIGHT = '[data-testid="world-light"]';
const LIGHT_VALUE = '[data-testid="world-light-value"]';

// Six stops separate 300 lx from 10 lx on the log light slider.
const LIGHT_STEPS = 6;

async function stepLight(page: Page, key: "ArrowLeft" | "ArrowRight", want: string): Promise<void> {
  const thumb = page.locator(LIGHT);
  await thumb.scrollIntoViewIfNeeded();
  await thumb.focus();
  for (let k = 0; k < LIGHT_STEPS; k += 1) await page.keyboard.press(key);
  await page.waitForFunction(
    ([field, want]) => document.querySelector(field)?.getAttribute("data-frame") === want,
    [LIGHT_VALUE, want] as const,
    { timeout: 10_000 },
  );
}

const FADE_CYCLE_S = 3.1;

// The OLED Block's sketch turns the display on and starts sending its frame at about 130 ms
// of simulated time, and the frame is whole by 170 ms. Its I2C traffic runs at a few ms a
// second in the Worker, so the check waits on the glass, not on the clock, and asks only for
// the first lit pixels the session sends.
const SCREEN_WAIT_MS = 150_000;

/** Waits until the page draws a frame the screen holds: the `glass` node of `ref`
 * shows, as its emissive map, at least one white pixel. */
async function showScreen(page: Page, ref: string, shotName: string | null): Promise<void> {
  await page.waitForFunction(
    (name) => {
      const glass = window.orbeViewer.get().scene.getObjectByName(name)?.getObjectByName("glass");
      const material = glass?.material ?? glass?.children?.[0]?.material;
      const data = material?.emissiveMap?.image?.data;
      if (data === undefined) return false;
      for (let k = 0; k < data.length; k += 4) if (data[k] === 255) return true;
      return false;
    },
    ref,
    { timeout: SCREEN_WAIT_MS },
  );
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
}

/** Waits until at least one `glass` node under `ref` shows a lit red LED dot (R >= 128). */
async function showMatrix(page: Page, ref: string, shotName: string | null): Promise<void> {
  await page.waitForFunction(
    (name) => {
      const root = window.orbeViewer.get().scene.getObjectByName(name);
      if (root === undefined) return false;
      let lit = false;
      root.traverse((node) => {
        if (lit || node.name !== "glass") return;
        const material = node.material ?? node.children?.[0]?.material;
        const data = material?.emissiveMap?.image?.data;
        if (data === undefined) return;
        for (let k = 0; k < data.length; k += 4) {
          if (data[k] >= 128) {
            lit = true;
            return;
          }
        }
      });
      return lit;
    },
    ref,
    { timeout: SCREEN_WAIT_MS },
  );
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
}

/** Eight LEDs on a 74HC595. The sketch walks one lit LED from QA (led1) to QH (led8) and back. */
async function showShift(page: Page, block: RepoBlock, shotName: string | null): Promise<void> {
  const firstHandle = await page.waitForFunction(
    () => {
      const glows = [1, 2, 3, 4, 5, 6, 7, 8].map((n) => {
        const body = window.orbeViewer.get().scene.getObjectByName(`@led${n}`)?.getObjectByName("body");
        const material = body?.material;
        return typeof material?.emissiveIntensity === "number" ? material.emissiveIntensity : -1;
      });
      return glows.some((glow) => glow > 0.15) && glows.some((glow) => glow < 0.05) ? glows : null;
    },
    null,
    { timeout: 30_000 },
  );
  const first = (await firstHandle.jsonValue()) as number[];
  expect(first.some((glow) => glow > 0.15), `${block.id} first frame has a lit LED`).toBe(true);
  expect(first.some((glow) => glow < 0.05), `${block.id} first frame has a dark LED`).toBe(true);

  const secondHandle = await page.waitForFunction(
    (prev) => {
      const glows = [1, 2, 3, 4, 5, 6, 7, 8].map((n) => {
        const body = window.orbeViewer.get().scene.getObjectByName(`@led${n}`)?.getObjectByName("body");
        const material = body?.material;
        return typeof material?.emissiveIntensity === "number" ? material.emissiveIntensity : -1;
      });
      const turnedOff = glows.some((glow, index) => prev[index] > 0.15 && glow < 0.05);
      const turnedOn = glows.some((glow, index) => prev[index] < 0.05 && glow > 0.15);
      return turnedOff && turnedOn ? glows : null;
    },
    first,
    { timeout: 30_000 },
  );
  const second = (await secondHandle.jsonValue()) as number[];
  expect(second.some((glow, index) => first[index] > 0.15 && glow < 0.05), `${block.id} a lit LED turned off`).toBe(true);
  expect(second.some((glow, index) => first[index] < 0.05 && glow > 0.15), `${block.id} a dark LED turned on`).toBe(true);

  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
}

function lensColour(page: Page): Promise<{ r: number; g: number } | null> {
  return page.evaluate(() => {
    const node = window.orbeViewer.get().scene.getObjectByName("@board.led")?.getObjectByName("lens");
    const material = node?.material ?? node?.children?.[0]?.material;
    if (material === undefined) return null;
    return { r: material.emissive.r, g: material.emissive.g };
  });
}

/** The DevKitC-1 Block: a press changes `@board.led` from red to green. */
async function showRgb(page: Page, block: RepoBlock, canvas: boolean, shotName: string | null): Promise<void> {
  await page.waitForFunction(() => {
    const node = window.orbeViewer.get().scene.getObjectByName("@board.led")?.getObjectByName("lens");
    const material = node?.material ?? node?.children?.[0]?.material;
    return material !== undefined && material.emissive.r > material.emissive.g && material.emissiveIntensity > 0.05;
  }, null, { timeout: 120_000 });
  const wall0 = Date.now();
  const sim0 = await simulatedSeconds(page);
  const stem = await pointOn(page, "@btn1", "stem", canvas);
  await page.mouse.move(stem.x, stem.y);
  await page.mouse.down();
  await page.waitForFunction(() => {
    const node = window.orbeViewer.get().scene.getObjectByName("@board.led")?.getObjectByName("lens");
    const material = node?.material ?? node?.children?.[0]?.material;
    return material !== undefined && material.emissive.g > material.emissive.r;
  }, null, { timeout: 120_000 });
  const rate = ((await simulatedSeconds(page)) - sim0) / ((Date.now() - wall0) / 1000);
  console.log(`${block.id}: ${rate.toFixed(3)} simulated seconds per wall second`);
  expect(rate, `${block.id} time`).toBeGreaterThan(0);
  expect((await lensColour(page))?.g).toBeGreaterThan((await lensColour(page))?.r ?? 1);
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
  await page.mouse.up();
}

function relayLit(page: Page, ref: string, above: boolean, full: boolean): Promise<unknown> {
  return page.waitForFunction(
    ({ above, ref, full }) => {
      const glow = window.orbeViewer.get().scene.getObjectByName(ref)?.getObjectByName("body")?.material?.emissiveIntensity ?? 0;
      const on = full ? 0.5 : 0.15;
      return above ? glow > on : glow < 0.05;
    },
    { above, ref, full },
    { timeout: 120_000 },
  );
}

/** The Nano toggles the module once a second. The indicator and the load LED follow. */
async function showRelay(page: Page, shotName: string | null): Promise<void> {
  const indicator = "@relay.led";
  await relayLit(page, indicator, true, false);
  await relayLit(page, "@led1", true, true);
  await relayLit(page, indicator, false, false);
  await relayLit(page, "@led1", false, true);
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
}

/** The 7-segment Block: after a short count, at least one segment is lit. */
async function showDigit(page: Page, block: RepoBlock, shotName: string | null): Promise<void> {
  await waitSimulatedPast(page, 0.3);
  const brightest = await page.evaluate(() => {
    const root = window.orbeViewer.get().scene.getObjectByName("@disp");
    return ["a", "b", "c", "d", "e", "f", "g"].reduce((best, name) => {
      const node = root?.getObjectByName(`seg-${name}`);
      const material = node?.material ?? node?.children?.[0]?.material;
      return Math.max(best, Number(material?.emissiveIntensity ?? 0));
    }, 0);
  });
  expect(brightest, `${block.id} segment`).toBeGreaterThan(0.2);
  expect(await simulatedSeconds(page), `${block.id} time`).toBeGreaterThan(0.3);
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
}

/** A one-time sweep would be over and holding by this simulated time. */
const SWEEP_LATE_S = 2;
/** Degrees the horn must span past SWEEP_LATE_S to prove it is still turning. */
const SWEEP_SPAN_DEG = 20;

/**
 * Servo Blocks keep turning the horn past 2 s of simulated time, whether slowly like
 * nano-servo-sweep (~68°/s) or between stops like nano-aa-pack (0° and 180°). Wait until
 * simulated time is past 2 s and at least one frame has posed the horn there, then sample
 * the signed turn around its -Z joint axis on every animation frame until the span exceeds
 * 20°. Measuring the signed angle keeps opposite stops (such as -85.7° and +90°) 175.7° apart
 * instead of folding them onto 85.7° and 90°, and waiting on rendered frames avoids missing
 * motion when SwiftShader draws only a few frames per simulated second.
 */
async function showServo(page: Page, block: RepoBlock, start: number): Promise<void> {
  const from = Math.max(start, SWEEP_LATE_S);
  await waitSimulatedPast(page, from);
  await page.evaluate(() => {
    window.orbeTurnSpan = undefined;
    return new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done())));
  });
  try {
    await page.waitForFunction(
      (need) => {
        const q = window.orbeViewer.get().scene.getObjectByName("@servo")?.getObjectByName("horn")?.quaternion;
        if (q === undefined) return false;
        const sign = q.w < 0 ? -1 : 1;
        const turn = (2 * Math.atan2(-q.z * sign, q.w * sign) * 180) / Math.PI;
        const span = window.orbeTurnSpan ?? { min: turn, max: turn };
        span.min = Math.min(span.min, turn);
        span.max = Math.max(span.max, turn);
        window.orbeTurnSpan = span;
        return span.max - span.min > need;
      },
      SWEEP_SPAN_DEG,
      { timeout: 30_000 },
    );
  } catch (error) {
    if (!(error instanceof Error) || !error.message.includes("Timeout")) throw error;
  }
  const span = await page.evaluate(() => window.orbeTurnSpan ?? null);
  expect(span, `${block.id} horn`).not.toBeNull();
  expect((span?.max ?? 0) - (span?.min ?? 0), `${block.id} horn turned ${span?.min}° to ${span?.max}° from centre`).toBeGreaterThan(SWEEP_SPAN_DEG);
}

/** The scene's shortened warm-up, in simulated seconds, with a margin. */
const PIR_WARMUP_S = 2.2;

/**
 * The PIR Block: once the sensor's warm-up is over, the page's motion toggle sends
 * `set @pir.motion true`, the LED lights and the serial says so. Turning it off lets the LED go
 * dark after the sensor's 5 s delay.
 */
async function showPir(page: Page, block: RepoBlock, shotName: string | null): Promise<void> {
  await waitSimulatedPast(page, PIR_WARMUP_S);
  expect(await ledGlow(page), `${block.id} LED before motion`).toBeLessThan(0.05);
  const motion = page.locator('[data-testid="param-pir-motion"]');
  const shown = page.locator('[data-testid="param-pir-motion-value"]');
  const strip = page.locator(SERIAL);
  await motion.click();
  await expect(shown, `${block.id} motion on`).toHaveText("true");
  await waitGlow(page, true);
  await expect(strip, `${block.id} motion detected`).toContainText("Motion detected!", { timeout: 30_000 });
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
  await motion.click();
  await expect(shown, `${block.id} motion off`).toHaveText("false");
  await expect(strip, `${block.id} motion ended`).toContainText("Motion ended!", { timeout: 30_000 });
  await waitGlow(page, false);
}

/** Detents the encoder check turns, and the shaft's degrees for each: 30 detents a turn. */
const ENCODER_DETENTS = 3;
const ENCODER_DEG = 12;

/** The encoder shaft's turn about its joint axis, -Z, in degrees. */
function encoderTurn(page: Page): Promise<number | null> {
  return page.evaluate(() => {
    const q = window.orbeViewer.get().scene.getObjectByName("@enc.encoder")?.getObjectByName("shaft")?.quaternion;
    if (q === undefined) return null;
    const sign = q.w < 0 ? -1 : 1;
    return (2 * Math.atan2(-q.z * sign, q.w * sign) * 180) / Math.PI;
  });
}

/**
 * A KY-040 Block: the stepper's + turns the knob one detent a click. The shaft turns 12° a
 * detent in the page, the sketch counts each detent over Serial, and pressing the body closes SW.
 */
async function showEncoder(page: Page, block: RepoBlock, canvas: boolean, shotName: string | null): Promise<void> {
  const strip = page.locator(SERIAL);
  // The Nano sketch prints its first line on its first loop and the S3 sketch prints `ready`.
  await expect(strip, `${block.id} started`).toContainText(/count=0 btn=0|ready/, { timeout: 60_000 });
  expect(await encoderTurn(page), `${block.id} shaft at rest`).toBeCloseTo(0, 3);
  const value = page.locator('[data-testid="param-enc-detents-value"]');
  const inc = page.locator('[data-testid="param-enc-detents-inc"]');
  await inc.scrollIntoViewIfNeeded();
  for (let k = 1; k <= ENCODER_DETENTS; k += 1) {
    await inc.click();
    // Each click steps from the value the last frame showed, so wait for that frame first.
    await expect(value, `${block.id} detents`).toHaveAttribute("data-frame", String(k), { timeout: 30_000 });
  }
  await expect(strip, `${block.id} counted`).toContainText(new RegExp(`count=${ENCODER_DETENTS} btn=0`), { timeout: 30_000 });
  await page.waitForFunction(
    (want) => {
      const q = window.orbeViewer.get().scene.getObjectByName("@enc.encoder")?.getObjectByName("shaft")?.quaternion;
      if (q === undefined) return false;
      const sign = q.w < 0 ? -1 : 1;
      return Math.abs((2 * Math.atan2(-q.z * sign, q.w * sign) * 180) / Math.PI - want) < 0.5;
    },
    ENCODER_DETENTS * ENCODER_DEG,
    { timeout: 30_000 },
  );
  expect(await encoderTurn(page), `${block.id} shaft turned`).toBeCloseTo(ENCODER_DETENTS * ENCODER_DEG, 1);
  const body = await pointOn(page, "@enc.sw", "", canvas);
  await page.mouse.move(body.x, body.y);
  await page.mouse.down();
  await expect(strip, `${block.id} pressed`).toContainText(/count=0 btn=1/, { timeout: 30_000 });
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
  await page.mouse.up();
  await expect(strip, `${block.id} released`).toContainText(/count=0 btn=0\s*$/, { timeout: 30_000 });
}

/** Where pixel (x, y) of the 360 x 360 image on `ref`'s glass is on the page: the centre of that
 * pixel on the glass node's top face, which the image spans from its +y edge down. */
function glassPixel(page: Page, ref: string, x: number, y: number, canvas: boolean): Promise<{ x: number; y: number }> {
  return page.evaluate(
    ([ref, x, y, canvas]) => {
      const { scene, camera, size } = window.orbeViewer.get();
      let mesh;
      scene
        .getObjectByName(ref)
        ?.getObjectByName("glass")
        ?.traverse((object) => {
          if (object.isMesh && mesh === undefined) mesh = object;
        });
      if (mesh === undefined) throw new Error(`no ${ref} glass`);
      mesh.geometry.computeBoundingBox();
      const box = mesh.geometry.boundingBox;
      const local = box.max.clone();
      local.x = box.min.x + ((x + 0.5) / 360) * (box.max.x - box.min.x);
      local.y = box.max.y - ((y + 0.5) / 360) * (box.max.y - box.min.y);
      const at = mesh.localToWorld(local).project(camera);
      const origin = canvas ? document.querySelector("canvas").getBoundingClientRect() : { left: 0, top: 0 };
      return { x: origin.left + ((at.x + 1) / 2) * size.width, y: origin.top + ((1 - at.y) / 2) * size.height };
    },
    [ref, x, y, canvas] as const,
  );
}

/** The red, green and blue glow of each of the knob's 12 ring LEDs, 0 to 1 times its intensity. */
function knobRing(page: Page): Promise<number[][]> {
  return page.evaluate(() =>
    Array.from({ length: 12 }, (_, k) => {
      const lens = window.orbeViewer.get().scene.getObjectByName(`@knob.px${k + 1}`)?.getObjectByName("lens");
      const material = lens?.material ?? lens?.children?.[0]?.material;
      if (material === undefined) return [0, 0, 0];
      const i = material.emissiveIntensity;
      return [material.emissive.r * i, material.emissive.g * i, material.emissive.b * i];
    }),
  );
}

/** Types `to` into `@knob.detents`, which turns the knob there one detent at a time. */
async function turnKnob(page: Page, block: RepoBlock, to: number): Promise<void> {
  const value = page.locator('[data-testid="param-knob-detents-value"]');
  await value.scrollIntoViewIfNeeded();
  await value.fill(String(to));
  await value.press("Enter");
  await expect(value, `${block.id} detents`).toHaveAttribute("data-frame", String(to), { timeout: 30_000 });
}

/** A point on the page's empty floor, away from the part and the panels. */
const VIEW_CORNER = { x: 1200, y: 680 };

/** The knob-dial Block: the dial draws, the knob moves the value and the ring, and a tap on the
 * glass switches the colour. The top view shows the glass square on, row 0 at the top. */
async function showKnob(page: Page, block: RepoBlock, canvas: boolean, shotName: string | null): Promise<void> {
  const strip = page.locator(SERIAL);
  // Each state's picture, which `shot` saves only when renders are asked for.
  const name = shotName ?? block.id;
  const glassLit = () =>
    page.waitForFunction(
      () => {
        const glass = window.orbeViewer.get().scene.getObjectByName("@knob.lcd")?.getObjectByName("glass");
        const material = glass?.material ?? glass?.children?.[0]?.material;
        return material?.emissiveMap !== undefined && material.emissiveMap !== null && material.emissiveIntensity > 0.5;
      },
      null,
      { timeout: SCREEN_WAIT_MS },
    );
  await page.keyboard.press("t");
  await expect(strip, `${block.id} ready`).toContainText(/value=0 mode=warm[\s\S]*dial ready/, { timeout: 60_000 });
  await glassLit();
  expect(await knobRing(page), `${block.id} ring dark`).toEqual(Array.from({ length: 12 }, () => [0, 0, 0]));
  await shot(page, `${name}-rest`);
  await turnKnob(page, block, 7);
  await expect(strip, `${block.id} turned`).toContainText(/value=35 mode=warm/, { timeout: 30_000 });
  await expect.poll(async () => (await knobRing(page)).map(([r]) => r > 0.5), { timeout: 30_000 }).toEqual([
    true, true, true, true, false, false, false, false, false, false, false, false,
  ]);
  await shot(page, `${name}-turned`);
  const at = await glassPixel(page, "@knob.lcd", 180, 300, canvas);
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await expect(strip, `${block.id} tapped`).toContainText(/tap x=180 y=300\nvalue=35 mode=cool/, { timeout: 30_000 });
  await page.mouse.up();
  // Off the glass, so the picture shows no hover outline.
  await page.mouse.move(VIEW_CORNER.x, VIEW_CORNER.y);
  await expect.poll(async () => (await knobRing(page)).slice(0, 4).every(([r, , b]) => r < 0.05 && b > 0.5), { timeout: 30_000 }).toBe(true);
  await shot(page, `${name}-tapped`);
  await turnKnob(page, block, 20);
  await expect(strip, `${block.id} full`).toContainText(/value=100 mode=cool/, { timeout: 60_000 });
  await expect.poll(async () => (await knobRing(page)).every(([r, , b]) => r < 0.05 && b > 0.5), { timeout: 30_000 }).toBe(true);
  await shot(page, `${name}-ring-lit`);
  // The viewer takes `t` only while no field has the focus.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("t");
  await shot(page, `${name}-tilted`);
}

/** Play, require simulated time to move, and check the behaviour the scene declares. */
export async function showBlock(page: Page, block: RepoBlock, canvas: boolean, shotName: string | null): Promise<void> {
  await page.locator("canvas").scrollIntoViewIfNeeded();
  if ((await textOf(page, "state")) !== "playing") {
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
  }
  // The site is already playing when its page opens, so measure from here, not from t = 0.
  const start = await simulatedSeconds(page);
  if (block.kind === "network") {
    await showNetwork(page, block, shotName);
    return;
  }
  if (block.kind === "relay") {
    await showRelay(page, shotName);
    return;
  }
  if (block.kind === "fade") {
    await page.evaluate(() => {
      window.orbeGlowSpan = undefined;
      const sample = () => {
        const glow = Number(window.orbeViewer.get().scene.getObjectByName("@led1").getObjectByName("body").material.emissiveIntensity);
        const span = window.orbeGlowSpan ?? { min: glow, max: glow };
        span.min = Math.min(span.min, glow);
        span.max = Math.max(span.max, glow);
        window.orbeGlowSpan = span;
      };
      sample();
      window.orbeGlowTimer = window.setInterval(sample, 50);
    });
    // The fade sketch climbs and falls in 102 steps of 30 ms, so watch one whole cycle.
    try {
      await waitSimulatedPast(page, start + FADE_CYCLE_S);
    } finally {
      await page.evaluate(() => window.clearInterval(window.orbeGlowTimer));
    }
    const span = await page.evaluate(() => window.orbeGlowSpan ?? { min: 0, max: 0 });
    expect(span.max - span.min, `${block.id} brightness`).toBeGreaterThan(0.2);
    expect(await simulatedSeconds(page), `${block.id} time`).toBeGreaterThan(Math.max(1, start + FADE_CYCLE_S));
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "shift") {
    await showShift(page, block, shotName);
    return;
  }
  if (block.kind === "rgb") {
    await showRgb(page, block, canvas, shotName);
    return;
  }
  if (block.kind === "tone") {
    // A transistor switching the coil takes a few hundred steps on each edge.
    await waitSimulatedPast(page, Math.max(1, start), 60_000);
    expect(await simulatedSeconds(page), `${block.id} time`).toBeGreaterThan(Math.max(1, start));
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "servo") {
    await showServo(page, block, start);
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "battery") {
    await waitGlow(page, true);
    const strip = page.locator(SERIAL);
    await expect(strip, `${block.id} idle voltage`).toContainText(/bat=8\.9/, { timeout: 30_000 });
    const stem = await pointOn(page, "@btn1", "stem", canvas);
    await page.mouse.move(stem.x, stem.y);
    await page.mouse.down();
    await expect(strip, `${block.id} sag voltage`).toContainText(/bat=8\.3/, { timeout: 30_000 });
    expect(await ledGlow(page)).toBeGreaterThan(0.5);
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    await page.mouse.up();
    return;
  }
  if (block.kind === "temperature") {
    const strip = page.locator(SERIAL);
    await expect(strip, `${block.id} ambient temp`).toContainText(/temp=25\.0 C/, { timeout: 30_000 });
    await waitGlow(page, false);
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "pir") {
    await showPir(page, block, shotName);
    return;
  }
  if (block.kind === "ds18b20") {
    const strip = page.locator(SERIAL);
    await expect(strip, `${block.id} both sensors`).toContainText(/Sensor 1: 25\.00 C/, { timeout: 60_000 });
    await expect(strip, `${block.id} first sensor`).toContainText(/Sensor 0: 25\.00 C/);
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "tmp36") {
    const strip = page.locator(SERIAL);
    await expect(strip, `${block.id} ambient temp`).toContainText(/voltage=0\.7[45] V, temp=2[45]\.\d C/, { timeout: 30_000 });
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "ultrasonic") {
    const strip = page.locator(SERIAL);
    await expect(strip, `${block.id} default distance`).toContainText(/Distance: 99\.\d cm/, { timeout: 30_000 });
    const slider = page.locator('[data-testid="param-us-distance"]');
    await expect(slider).toHaveAttribute("type", "range");
    await slider.scrollIntoViewIfNeeded();
    await slider.fill("50");
    await expect(slider).toHaveAttribute("aria-valuetext", "0.5 m");
    await expect(strip, `${block.id} moved distance`).toContainText(/Distance: 49\.\d cm/, { timeout: 30_000 });
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "digit") {
    await showDigit(page, block, shotName);
    return;
  }
  if (block.kind === "rgbled") {
    const waitDie = (node: string, above: boolean) =>
      page.waitForFunction(
        ({ node, above }) => {
          const glow = window.orbeViewer.get().scene.getObjectByName("@rgb")?.getObjectByName(node)?.material?.emissiveIntensity ?? 0;
          return above ? glow > 0.2 : glow < 0.05;
        },
        { node, above },
        { timeout: 30_000 },
      );
    await waitDie("die-red", true);
    await waitDie("die-green", true);
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "encoder") {
    await showEncoder(page, block, canvas, shotName);
    return;
  }
  if (block.kind === "knob") {
    await showKnob(page, block, canvas, shotName);
    return;
  }
  if (block.kind === "joystick") {
    const strip = page.locator(SERIAL);
    await expect(strip, `${block.id} center`).toContainText(/x=51[12] y=51[12] btn=0/, { timeout: 30_000 });
    const xInput = page.locator('[data-testid="param-joy-x-position-value"]');
    await xInput.scrollIntoViewIfNeeded();
    await xInput.fill("0.9");
    await xInput.press("Enter");
    await expect(strip, `${block.id} moved x`).toContainText(/x=921 y=51[12] btn=0/, { timeout: 30_000 });
    const cap = await pointOn(page, "@joy.sw", "plunger", canvas);
    await page.mouse.move(cap.x, cap.y);
    await page.mouse.down();
    await expect(strip, `${block.id} pressed`).toContainText(/x=921 y=51[12] btn=1/, { timeout: 30_000 });
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    await page.mouse.up();
    await expect(strip, `${block.id} released`).toContainText(/x=921 y=51[12] btn=0\s*$/, { timeout: 30_000 });
    return;
  }
  if (block.kind === "mpu6050") {
    const strip = page.locator(SERIAL);
    await expect(strip, `${block.id} at rest`).toContainText(/ax=0\.00 ay=0\.00 az=1\.00 g gx=0\.0 gy=0\.0 gz=0\.0 deg\/s t=25\.00 C/, { timeout: 30_000 });
    const group = page.locator('[data-testid="param-group-imu-toggle"]');
    await group.scrollIntoViewIfNeeded();
    await group.click();
    const ax = page.locator('[data-testid="param-imu-accel_x-value"]');
    await ax.fill("0.5");
    await ax.press("Enter");
    const gz = page.locator('[data-testid="param-imu-gyro_z-value"]');
    await gz.fill("90");
    await gz.press("Enter");
    await expect(strip, `${block.id} moved`).toContainText(/ax=0\.50 ay=0\.00 az=1\.00 g gx=0\.0 gy=0\.0 gz=90\.0 deg\/s/, { timeout: 30_000 });
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "keypad") {
    const strip = page.locator(SERIAL);
    await expect(strip, `${block.id} ready`).toContainText(/ready/, { timeout: 30_000 });
    const k1 = await pointOn(page, "@pad.k1", "cap", canvas);
    await page.mouse.move(k1.x, k1.y);
    await page.mouse.down();
    await expect(strip, `${block.id} k1`).toContainText(/key=1/, { timeout: 30_000 });
    await page.mouse.up();
    const k5 = await pointOn(page, "@pad.k5", "cap", canvas);
    await page.mouse.move(k5.x, k5.y);
    await page.mouse.down();
    await expect(strip, `${block.id} k5`).toContainText(/key=5/, { timeout: 30_000 });
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    await page.mouse.up();
    const khash = await pointOn(page, "@pad.khash", "cap", canvas);
    await page.mouse.move(khash.x, khash.y);
    await page.mouse.down();
    await expect(strip, `${block.id} khash`).toContainText(/key=#/, { timeout: 30_000 });
    await page.mouse.up();
    return;
  }
  if (block.kind === "pixels" || block.kind === "ring") {
    const prefix = block.kind === "ring" ? "@ring" : "@stick";
    const count = block.kind === "ring" ? 16 : 8;
    const indices = Array.from({ length: count }, (_, idx) => idx + 1);
    const firstHandle = await page.waitForFunction(
      ({ prefix, indices }) => {
        const scene = window.orbeViewer.get().scene;
        const pixels = indices.map((n) => {
          const node = scene.getObjectByName(`${prefix}.px${n}`)?.getObjectByName("lens");
          const material = node?.material ?? node?.children?.[0]?.material;
          if (material === undefined) return null;
          return { r: material.emissive.r, g: material.emissive.g, b: material.emissive.b, i: material.emissiveIntensity };
        });
        if (!pixels.every((pixel) => pixel !== null && pixel.i > 0.2)) return null;
        const seen = new Set(pixels.map((pixel) => `${pixel!.r.toFixed(3)},${pixel!.g.toFixed(3)},${pixel!.b.toFixed(3)}`));
        return seen.size > 1 ? pixels : null;
      },
      { prefix, indices },
      { timeout: 30_000 },
    );
    const first = (await firstHandle.jsonValue()) as { r: number; g: number; b: number; i: number }[];
    expect(first.every((colour) => colour.i > 0.2), `${block.id} glow`).toBe(true);
    const firstSeen = new Set(first.map((colour) => `${colour.r.toFixed(3)},${colour.g.toFixed(3)},${colour.b.toFixed(3)}`));
    expect(firstSeen.size, `${block.id} colours`).toBeGreaterThan(1);

    const secondHandle = await page.waitForFunction(
      ({ prefix, indices, prev }) => {
        const scene = window.orbeViewer.get().scene;
        const pixels = indices.map((n) => {
          const node = scene.getObjectByName(`${prefix}.px${n}`)?.getObjectByName("lens");
          const material = node?.material ?? node?.children?.[0]?.material;
          if (material === undefined) return null;
          return { r: material.emissive.r, g: material.emissive.g, b: material.emissive.b, i: material.emissiveIntensity };
        });
        if (!pixels.every((pixel) => pixel !== null && pixel.i > 0.2)) return null;
        const moved = pixels.some(
          (pixel, index) =>
            Math.abs(pixel!.r - prev[index].r) > 0.05 ||
            Math.abs(pixel!.g - prev[index].g) > 0.05 ||
            Math.abs(pixel!.b - prev[index].b) > 0.05,
        );
        return moved ? pixels : null;
      },
      { prefix, indices, prev: first },
      { timeout: 30_000 },
    );
    const second = (await secondHandle.jsonValue()) as { r: number; g: number; b: number; i: number }[];
    expect(second.every((colour) => colour.i > 0.2), `${block.id} glow after move`).toBe(true);
    const secondSeen = new Set(second.map((colour) => `${colour.r.toFixed(3)},${colour.g.toFixed(3)},${colour.b.toFixed(3)}`));
    expect(secondSeen.size, `${block.id} colours after move`).toBeGreaterThan(1);
    expect(
      second.some(
        (pixel, index) =>
          Math.abs(pixel.r - first[index].r) > 0.05 ||
          Math.abs(pixel.g - first[index].g) > 0.05 ||
          Math.abs(pixel.b - first[index].b) > 0.05,
      ),
      `${block.id} colours changed`,
    ).toBe(true);
    expect(await simulatedSeconds(page), `${block.id} time`).toBeGreaterThan(0.05);
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "serial") {
    await showSerial(page, block);
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    return;
  }
  if (block.kind === "screen") {
    await showScreen(page, "@oled.display", shotName);
    return;
  }
  if (block.kind === "lcd") {
    await showScreen(page, "@lcd.display", shotName);
    return;
  }
  if (block.kind === "matrix") {
    await showMatrix(page, "@matrix", shotName);
    return;
  }
  await waitSimulatedPast(page, Math.max(1, start));
  expect(await simulatedSeconds(page), `${block.id} time`).toBeGreaterThan(1);
  if (block.kind === "button") {
    const stem = await pointOn(page, "@btn1", "stem", canvas);
    await page.mouse.move(stem.x, stem.y);
    await page.mouse.down();
    await waitGlow(page, true);
    expect(await ledGlow(page)).toBeGreaterThan(0.5);
    if (shotName !== null) {
      await page.locator("canvas").scrollIntoViewIfNeeded();
      await shot(page, shotName);
    }
    await page.mouse.up();
    await waitGlow(page, false);
    expect(await ledGlow(page)).toBeLessThan(0.05);
    return;
  }
  await page.waitForSelector(LIGHT, { timeout: 30_000 });
  const frame = await page.locator(LIGHT_VALUE).getAttribute("data-frame");
  expect(frame, `${block.id} starts in the light`).toBe("300");
  await waitGlow(page, false);
  await stepLight(page, "ArrowLeft", "10");
  await waitGlow(page, true);
  expect(await ledGlow(page)).toBeGreaterThan(0.5);
  if (shotName !== null) {
    await page.locator("canvas").scrollIntoViewIfNeeded();
    await shot(page, shotName);
  }
  await stepLight(page, "ArrowRight", "300");
  await waitGlow(page, false);
  expect(await ledGlow(page)).toBeLessThan(0.05);
}
