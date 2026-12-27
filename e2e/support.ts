import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { test as base, type BrowserContext, expect, chromium, firefox, webkit, type Page } from "@playwright/test";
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
      /** Each `cmd` the page sent a session's Worker, in order. */
      sent: string[];
    };
    orbeGlowSpan?: { min: number; max: number };
    orbeHalo?: { points: number[]; first?: Uint8Array; last?: Uint8Array };
    orbeGlowTimer?: number;
    orbeTurnSpan?: { min: number; max: number };
    lastPointer?: number;
    /** Each place the picture has stood in. */
    places: Set<string>;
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
        // A dial's pick target is not visible, and is no place a person would point at.
        if (!mesh.isMesh || !mesh.visible) return;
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

/** The red, green and blue, 0 to 255, the page's next frame draws at each point, in CSS pixels
 * from the canvas's top left. */
export function canvasColours(page: Page, points: readonly { x: number; y: number }[]): Promise<number[][]> {
  return page.evaluate(
    (points) =>
      new Promise<number[][]>((resolve, reject) => {
        const get = window.orbeViewer.get;
        const state = get();
        // Priority 2 runs after the effect composer, at 1, has drawn the frame.
        const stop = state.internal.subscribe(
          {
            current: () => {
              stop();
              const gl = state.gl.getContext();
              const canvas = state.gl.domElement;
              const sx = canvas.width / canvas.clientWidth;
              const sy = canvas.height / canvas.clientHeight;
              gl.bindFramebuffer(gl.FRAMEBUFFER, null);
              resolve(
                points.map(({ x, y }) => {
                  const pixel = new Uint8Array(4);
                  gl.readPixels(Math.round(x * sx), canvas.height - 1 - Math.round(y * sy), 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
                  return [pixel[0], pixel[1], pixel[2]];
                }),
              );
            },
          },
          2,
          { getState: get },
        );
        state.invalidate();
        setTimeout(() => reject(new Error("the page drew no frame")), 10_000);
      }),
    points,
  );
}

/** Hides the floor, and gives points of the canvas that show only the colour the floor fades into,
 * from a grid over its top third. No part is within 140 px of one, so no LED's halo reaches it. */
export function skyPoints(page: Page): Promise<{ x: number; y: number }[]> {
  return page.evaluate(() => {
    const { scene, camera, raycaster, size } = window.orbeViewer.get();
    const floor = scene.getObjectByName("stage-mat");
    floor.visible = false;
    const sky = [];
    const clear = (x: number, y: number) => {
      raycaster.setFromCamera({ x: (x / size.width) * 2 - 1, y: -(y / size.height) * 2 + 1 }, camera);
      return raycaster.intersectObjects(scene.children, true).every(({ object }) => object === floor);
    };
    const around = [-140, -70, 0, 70, 140];
    for (let y = 4; y < size.height / 3; y += 24) {
      for (let x = 4; x < size.width; x += 48) {
        if (around.every((dx) => around.every((dy) => clear(x + dx, y + dy)))) sky.push({ x, y });
      }
    }
    return sky;
  });
}

/** The colour the background a page starts with fades into, on a light page and on a dark one. */
export const BACKS = { light: "#c3ad8b", dark: "#1f1610" } as const;

/** Turns the page light or dark, as the site's button does, and waits until the canvas draws the
 * background that goes with it. */
export async function stageTheme(page: Page, theme: keyof typeof BACKS): Promise<void> {
  await page.evaluate((theme) => {
    document.documentElement.classList.remove("light", "dark");
    document.documentElement.classList.add(theme);
  }, theme);
  await page.waitForFunction((hex) => window.orbeViewer.get().scene.background?.getHexString() === hex, BACKS[theme].slice(1));
}

/** Picks a background in the More menu of a dark page, closes the menu, and waits until the canvas
 * fades into `back`, that background's far colour. */
export async function pickBackground(page: Page, id: string, back: string): Promise<void> {
  await page.getByTestId("more").click();
  await page.getByTestId(`background-${id}`).click();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId(`background-${id}`)).toHaveCount(0);
  await page.waitForFunction((hex) => window.orbeViewer.get().scene.background?.getHexString() === hex, back);
}

/** The viewer's cards: a page of `context` that has not saved its own layout starts with the
 * cards `open` open and every other card closed, and the list of inputs too, so a test clicks on the scene it expects. The
 * site's stage keeps its layout under `site`, the CLI page under `cli`. */
export async function startCards(context: BrowserContext, open: readonly string[], surface: "cli" | "site" = "cli"): Promise<void> {
  const cards = Object.fromEntries(["part", "probes", "serial", "warnings", "network", "test"].map((card) => [card, open.includes(card) ? "open" : "closed"]));
  await context.addInitScript(
    ([key, value]) => {
      try {
        if (window.localStorage.getItem(key) === null) window.localStorage.setItem(key, value);
      } catch {
        // A page with no storage starts with the surface's own layout.
      }
    },
    [`orbe-viewer-desk-${surface}`, JSON.stringify({ cards, raised: open.filter((each) => each !== "inputs"), inputs: open.includes("inputs") })] as const,
  );
}

/** Waits until the picture holds still in the room the cards leave: the camera's view offset is
 * the same for ten drawn frames running. A card opening or closing eases the picture there. On
 * two busy cores a large scene draws about one frame a second. */
export function viewSettled(page: Page): Promise<unknown> {
  return page.evaluate(
    () =>
      new Promise<void>((resolve, reject) => {
        let last = "";
        let same = 0;
        const timer = setTimeout(() => reject(new Error("the view kept moving")), 60_000);
        const look = () => {
          const view = window.orbeViewer.get().camera.view;
          const now = view?.enabled === true ? [view.fullWidth, view.fullHeight, view.offsetX, view.offsetY].map((v: number) => v.toFixed(2)).join() : "none";
          same = now === last ? same + 1 : 0;
          last = now;
          if (same >= 10) {
            clearTimeout(timer);
            resolve();
          } else requestAnimationFrame(look);
        };
        requestAnimationFrame(look);
      }),
  );
}

/** Waits until the page has drawn two more frames, so a change a test made shows on the canvas
 * and in the camera's matrices, however seldom a slow page draws. */
export function twoFrames(page: Page): Promise<unknown> {
  return page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
}

/** Opens a card from its chip, or from its row in More, unless it shows already. */
export async function openCard(page: Page, card: string): Promise<void> {
  const more = page.getByTestId("more");
  if (card === "warnings" || card === "network") await more.click();
  const chip = page.locator(`[data-testid="chip-${card}"]`);
  await chip.waitFor({ timeout: 30_000 });
  if ((await chip.getAttribute("aria-pressed")) !== "true") await chip.click();
  else if ((await more.getAttribute("aria-expanded")) === "true") await more.click();
  await page.locator(`[data-card="${card}"]`).waitFor();
}

/** Opens the list of inputs over the bar, unless it is open. */
export async function openInputs(page: Page): Promise<void> {
  const chip = page.getByTestId("chip-inputs");
  await chip.waitFor({ timeout: 30_000 });
  if ((await chip.getAttribute("aria-expanded")) !== "true") await chip.click();
  await page.getByTestId("inputs").waitFor();
}

/** The values the light's slider goes through. */
export const ROUND_LUX = [0, 1, 2, 3, 5, 10, 20, 30, 50, 100, 200, 300, 500, 1000, 2000, 3000, 5000, 10_000, 20_000, 30_000, 50_000, 100_000];

/** Sets the light to `lux`, one of {@link ROUND_LUX}, with the keys of its slider. */
export async function setLight(page: Page, lux: number): Promise<void> {
  await openInputs(page);
  await page.getByRole("slider", { name: "Light" }).focus();
  await page.keyboard.press("Home");
  for (let k = 0; k < ROUND_LUX.indexOf(lux); k += 1) await page.keyboard.press("ArrowRight");
  await expect(page.getByTestId("world-light-value")).toHaveAttribute("data-frame", String(lux), { timeout: 15_000 });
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
  t_ms?: number;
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

export function headedSession(): { ok: boolean; url: string | null; session: string | null; error: unknown; state?: string; runtime: string } {
  return JSON.parse(readFileSync(HEADED_SESSION, "utf8"));
}

/** One Block per runtime the page drives. `kind` says how `showBlock` shows it working. */
export type BlockKind = "button" | "network" | "rgb";

export interface RepoBlock {
  id: string;
  kind: BlockKind;
}

const READY_NODES: Record<BlockKind, readonly (readonly [string, string?])[]> = {
  button: [["@led1", "body"], ["@btn1", "stem"]],
  network: [["@board.led", "lens"]],
  rgb: [["@board.led", "lens"], ["@btn1", "stem"]],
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

async function simulatedSeconds(page: Page): Promise<number> {
  const text = await textOf(page, "time");
  const time = Number(text?.match(/t = ([0-9.]+) s/)?.[1]);
  if (!Number.isFinite(time)) throw new Error(`no simulated time in ${text}`);
  return time;
}

function waitSimulatedPast(page: Page, seconds: number, timeout = 30_000): Promise<unknown> {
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

function lensColour(page: Page): Promise<{ r: number; g: number } | null> {
  return page.evaluate(() => {
    const node = window.orbeViewer.get().scene.getObjectByName("@board.led")?.getObjectByName("lens");
    const material = node?.material ?? node?.children?.[0]?.material;
    if (material === undefined) return null;
    return { r: material.emissive.r, g: material.emissive.g };
  });
}

/** The DevKitC-1 Block: a press changes `@board.led` from red to green. */
async function showRgb(page: Page, block: RepoBlock, shotName: string | null): Promise<void> {
  await page.waitForFunction(() => {
    const node = window.orbeViewer.get().scene.getObjectByName("@board.led")?.getObjectByName("lens");
    const material = node?.material ?? node?.children?.[0]?.material;
    return material !== undefined && material.emissive.r > material.emissive.g && material.emissiveIntensity > 0.05;
  }, null, { timeout: 120_000 });
  const wall0 = Date.now();
  const sim0 = await simulatedSeconds(page);
  const stem = await pointOn(page, "@btn1", "stem");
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

/** Plays the Block and checks what it shows: a button lights @led1 while it is held, the
 * DevKitC-1's press turns `@board.led` from red to green, and a Wi-Fi sketch uses the network. */
export async function showBlock(page: Page, block: RepoBlock, shotName: string | null): Promise<void> {
  await page.locator("canvas").scrollIntoViewIfNeeded();
  if ((await textOf(page, "state")) !== "playing") {
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
  }
  if (block.kind === "network") {
    await showNetwork(page, block, shotName);
    return;
  }
  if (block.kind === "rgb") {
    await showRgb(page, block, shotName);
    return;
  }
  await waitSimulatedPast(page, 1);
  expect(await simulatedSeconds(page), `${block.id} time`).toBeGreaterThan(1);
  const stem = await pointOn(page, "@btn1", "stem");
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
}

/** Opens More, checks its whole menu is inside the view, and closes it. */
export async function menuFits(page: Page, at: string): Promise<void> {
  const menu = page.getByTestId("more-menu");
  await page.getByTestId("more").click();
  await expect(menu, at).toBeVisible();
  // The view takes a new width a frame after the page does.
  await expect
    .poll(
      () =>
        menu.evaluate((node) => {
          const view = node.closest("[data-testid=viewer]")!.getBoundingClientRect();
          const box = node.getBoundingClientRect();
          return Math.max(view.left - box.left, box.right - view.right, view.top - box.top, box.bottom - view.bottom);
        }),
      { message: `how far the menu passes the view's edge, ${at}` },
    )
    .toBeLessThanOrEqual(0);
  expect(await menu.evaluate((node) => node.scrollWidth - node.clientWidth), `what the menu cuts, ${at}`).toBeLessThanOrEqual(0);
  await page.keyboard.press("Escape");
  await expect(menu, at).toHaveCount(0);
}

export interface Camera {
  readonly position: number[];
  readonly target: number[];
}

/** Where the page's camera stands and looks. */
export function cameraOf(page: Page): Promise<Camera> {
  return page.evaluate(() => {
    const { camera, controls } = window.orbeViewer.get();
    return { position: camera.position.toArray(), target: controls.target.toArray() };
  });
}

/** The largest difference between two cameras' coordinates, in mm. */
export function moved(a: Camera, b: Camera): number {
  const all = [...a.position, ...a.target].map((value, index) => Math.abs(value - ([...b.position, ...b.target][index] ?? 0)));
  return Math.max(...all);
}

/** The side of the square cells [`renderAgainstPage`] averages, in pixels. A cell is wider than
 * the edge two drawings anti-alias apart, and narrower than a wire or a header. */
export const CELL = 8;

/** How `orbe render`'s picture differs from the page's canvas. `mean` is each pixel's largest
 * channel difference on average, `far` the share of pixels more than 48 apart, `camera` how far
 * the render's camera stands from the page's in mm, and `worst` the cells whose average colours
 * differ most, largest first, each its top left pixel and its largest channel difference. */
export interface AgainstPage {
  camera: number;
  mean: number;
  far: number;
  worst: { x: number; y: number; by: number }[];
}

/** Waits for the page's camera to settle, draws the session with `orbe render` at the canvas's
 * size with no labels into `out`, and compares the two pictures. The page is dark and on Grid
 * meanwhile, and dark and on the background it starts with afterwards. `orbe` runs the CLI on the
 * page's session. */
export async function renderAgainstPage(page: Page, orbe: (...args: string[]) => OrbeEnvelope, out: string): Promise<AgainstPage> {
  // `orbe render` draws on Grid as a dark page shows it.
  await stageTheme(page, "dark");
  await pickBackground(page, "grid", "0f1013");
  // The camera eases to its frame, so wait until two looks a frame apart agree.
  let before = await cameraOf(page);
  for (let look = 0; look < 100; look += 1) {
    await twoFrames(page);
    const now = await cameraOf(page);
    if (moved(before, now) < 1e-6) break;
    before = now;
  }
  const size = await page.evaluate(() => {
    const { size } = window.orbeViewer.get();
    return { width: Math.round(size.width), height: Math.round(size.height) };
  });
  // `orbe render` draws the circuit alone, without the marks on what a hand can touch.
  const marks = (visible: boolean) =>
    page.evaluate((visible) => {
      const marks = window.orbeViewer.get().scene.getObjectByName("marks");
      if (marks !== undefined) marks.visible = visible;
    }, visible);
  await marks(false);
  mkdirSync(join(out, ".."), { recursive: true });
  const rendered = orbe("render", "--size", `${size.width}x${size.height}`, "--labels", "none", "--out", out);
  expect(rendered.ok, JSON.stringify(rendered.error)).toBe(true);
  const camera = moved((rendered.data as { camera: Camera }).camera, before);
  const png = readFileSync(out).toString("base64");
  const compared = await page.evaluate(
    ([png, cell]) =>
      new Promise<Omit<AgainstPage, "camera">>((resolve, reject) => {
        const state = window.orbeViewer.get();
        const stop = state.internal.subscribe(
          {
            current: () => {
              stop();
              const gl = state.gl.getContext();
              const canvas = state.gl.domElement;
              const { width, height } = canvas;
              const drawn = new Uint8Array(width * height * 4);
              gl.bindFramebuffer(gl.FRAMEBUFFER, null);
              gl.readPixels(0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, drawn);
              const image = new Image();
              image.onerror = () => reject(new Error("the picture did not load"));
              image.onload = () => {
                const flat = document.createElement("canvas");
                [flat.width, flat.height] = [width, height];
                const context = flat.getContext("2d")!;
                context.drawImage(image, 0, 0, width, height);
                const picture = context.getImageData(0, 0, width, height).data;
                let sum = 0;
                let far = 0;
                const across = Math.ceil(width / cell);
                const cells = new Float64Array(across * Math.ceil(height / cell) * 4);
                for (let y = 0; y < height; y += 1) {
                  for (let x = 0; x < width; x += 1) {
                    // readPixels counts rows from the bottom.
                    const a = ((height - 1 - y) * width + x) * 4;
                    const b = (y * width + x) * 4;
                    const c = (Math.floor(y / cell) * across + Math.floor(x / cell)) * 4;
                    let most = 0;
                    for (let channel = 0; channel < 3; channel += 1) {
                      const by = drawn[a + channel]! - picture[b + channel]!;
                      most = Math.max(most, Math.abs(by));
                      cells[c + channel] += by;
                    }
                    cells[c + 3] += 1;
                    sum += most;
                    if (most > 48) far += 1;
                  }
                }
                const worst: { x: number; y: number; by: number }[] = [];
                for (let c = 0; c < cells.length; c += 4) {
                  const count = cells[c + 3]!;
                  const by = Math.max(...[0, 1, 2].map((channel) => Math.abs(cells[c + channel]! / count)));
                  worst.push({ x: ((c / 4) % across) * cell, y: Math.floor(c / 4 / across) * cell, by: Math.round(by * 10) / 10 });
                }
                worst.sort((p, q) => q.by - p.by);
                const pixels = width * height;
                resolve({ mean: sum / pixels, far: far / pixels, worst: worst.slice(0, 8) });
              };
              image.src = `data:image/png;base64,${png}`;
            },
          },
          2,
          { getState: window.orbeViewer.get },
        );
        state.invalidate();
        setTimeout(() => reject(new Error("the page drew no frame")), 10_000);
      }),
    [png, CELL] as const,
  );
  await marks(true);
  await pickBackground(page, "orbe", BACKS.dark.slice(1));
  return { camera, ...compared };
}
