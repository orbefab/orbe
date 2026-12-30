import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync } from "node:fs";
import { get as httpGet, type IncomingHttpHeaders } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { brotliDecompressSync, gunzipSync, gzipSync } from "node:zlib";
import type { BrowserContext, CDPSession, Frame, Page } from "@playwright/test";
import { FOOTER, LIMITS, MENU } from "@orbe/brand/links";
import type { SceneMessage } from "@orbe/viewer";
import { usable } from "@orbe/viewer/camera-frame";
import { drawScene, fromGltf } from "@orbe/viewer/draw";
import { type Group, Mesh } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import {
  BACKS,
  cameraOf,
  collectLogs,
  compareVersions,
  expect,
  ledGlow,
  menuFits,
  moved,
  openInputs,
  orbeJson,
  pointOn,
  registryDir,
  registryIds,
  REPO,
  shot,
  test,
  twoFrames,
  waitGlow,
  waitState,
} from "../../../e2e/support";

import worker from "../redirect.js";
import { readScenes } from "../build/pictures";
import { alsoNeeds, BLOCK_GROUPS, BLOCK_NOTES, boardName, CHOSEN_BLOCKS, sameBlock, shortTitle, wiresText } from "../src/blocks";
import { embedLine } from "../src/embed";
import { blockLicenseSummary } from "../src/format";
import { WHAT_IT_CHECKS } from "../src/llms";
import { readPack, SCENE } from "../src/pack";
import { PART_SECTIONS } from "../src/sections";

const INSTALL = /orbe add|cargo install|orbefab\.com\/orbe\/install\.sh/;
const VIEW = { width: 1280, height: 900 };
const QUERIES = ["led", "5 mm", "resistor 0603", "MICROCHIP", "opamp"];

type Weight = { requests: number; bytes: number; gzip: number; wasm: boolean };

function track(page: Page): { errors: string[]; urls: string[]; weight: () => Promise<Weight> } {
  const errors = collectLogs(page, "errors");
  const urls: string[] = [];
  const fetched: Promise<[string, number, number]>[] = [];
  page.on("request", (request) => urls.push(request.url()));
  page.on("requestfinished", (request) => {
    fetched.push(
      request
        .response()
        .then((response) => response?.body())
        .then((body): [string, number, number] => [
          request.url(),
          body?.length ?? 0,
          body === undefined ? 0 : gzipSync(body, { level: 6 }).length,
        ])
        .catch((): [string, number, number] => [request.url(), 0, 0]),
    );
  });
  const weight = async (): Promise<Weight> => {
    const sizes = await Promise.all(fetched);
    const sum = (at: number) => sizes.reduce((total, size) => total + size[at], 0);
    return { requests: sizes.length, bytes: sum(1), gzip: sum(2), wasm: sizes.some(([url]) => url.endsWith(".wasm")) };
  };
  return { errors, urls, weight };
}

async function instrument(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const workers: { terminated: boolean; created: number }[] = [];
    const created: string[] = [];
    const revoked = new Set<string>();
    const sent: string[] = [];
    const Original = window.Worker;
    window.Worker = class extends Original {
      created: number;
      terminated: boolean;
      constructor(...args: ConstructorParameters<typeof Worker>) {
        super(...args);
        this.created = created.length;
        this.terminated = false;
        workers.push(this);
      }
      override terminate(): void {
        this.terminated = true;
        super.terminate();
      }
      override postMessage(message: unknown, options?: StructuredSerializeOptions): void {
        if (typeof message === "string") sent.push((JSON.parse(message) as { cmd: string }).cmd);
        super.postMessage(message, options);
      }
    };
    const create = URL.createObjectURL.bind(URL);
    const revoke = URL.revokeObjectURL.bind(URL);
    URL.createObjectURL = (blob) => {
      const url = create(blob);
      created.push(url);
      return url;
    };
    URL.revokeObjectURL = (url) => {
      revoked.add(url);
      revoke(url);
    };
    window.orbeTrack = { workers, created, revoked, sent };
  });
}

async function openTracked(browser: { newContext(options: { viewport: { width: number; height: number } }): Promise<BrowserContext> }, url: string) {
  const context = await browser.newContext({ viewport: VIEW });
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const page = await context.newPage();
  const tracked = track(page);
  await instrument(page);
  await page.goto(url);
  return { context, page, ...tracked };
}

const bodyText = (page: Page) => page.evaluate(() => document.body.innerText);

/** The Block page's circuit runs, and its picture no longer covers it. */
const circuitLive = (page: Page) => expect(page.getByTestId("live-circuit")).toHaveAttribute("data-player", "live", { timeout: 60_000 });

/** Opens every fold of the page, so its text reads as it does to a visitor who opened them. */
const openFolds = (page: Page) =>
  page.evaluate(() => {
    for (const fold of document.querySelectorAll("details")) fold.open = true;
  });

function blockIds(): string[] {
  return registryIds("block");
}

interface RecordFile {
  path: string;
  sha256: string;
}

interface ServedRecord {
  title: string;
  license: string;
  files: RecordFile[];
}

/** The newest record the registry serves for `id`. */
function servedRecord(id: string): ServedRecord {
  const registry = registryDir();
  const index = JSON.parse(readFileSync(join(registry, "index.json"), "utf8")) as {
    items: { name: string; version: string; url: string }[];
  };
  const newest = newestRow(index.items, id);
  return JSON.parse(readFileSync(join(registry, newest.url), "utf8")) as ServedRecord;
}

function servedFile(id: string, path: string): string {
  const file = servedRecord(id).files.find((entry) => entry.path === path);
  if (file === undefined) throw new Error(`${id} has no ${path} in the registry`);
  return readFileSync(join(registryDir(), "files", file.sha256), "utf8");
}

/** The card line for a part the served Blocks place. A part only in the repo is not on the page. */
async function blocksLine(part: string): Promise<string> {
  const read = await sceneReader();
  const count = blockIds().filter((id) => read.parts(id).some((row) => row.part === part)).length;
  if (count < 1) throw new Error(`${part} is in no Block the registry serves`);
  return count === 1 ? "in 1 Block" : `in ${count} Blocks`;
}

/** Pages of the served Blocks whose scenes place `part`. */
async function blocksPlacing(part: string): Promise<string[]> {
  const read = await sceneReader();
  return blockIds()
    .filter((id) => read.parts(id).some((row) => row.part === part))
    .map((id) => `/orbe/blocks/${id}/`)
    .sort();
}

interface ListedPart {
  ref: string;
  part: string;
  press: boolean;
}

interface SceneReader {
  parts(id: string): ListedPart[];
  board(id: string): string;
}

/** The newest index row for one name. The site and the client show that version. */
function newestRow<T extends { name: string; version: string }>(items: readonly T[], name: string): T {
  const newest = items.filter((row) => row.name === name).sort((a, b) => compareVersions(a.version, b.version)).at(-1);
  if (newest === undefined) throw new Error(`${name} is not in the registry`);
  return newest;
}

/** One row per name, its newest version. An older listed row does not put a part on the page. */
function newestPerName<T extends { name: string; version: string }>(items: readonly T[]): T[] {
  const best = new Map<string, T>();
  for (const row of items) {
    const had = best.get(row.name);
    if (had === undefined || compareVersions(had.version, row.version) < 0) best.set(row.name, row);
  }
  return [...best.values()];
}

let scenes: Promise<SceneReader> | undefined;

/** The parts each Block places, from the same `sceneParts` the build called.
 * The copy is the one the site serves. A shared build has that copy and not `.scratch/site`. */
function sceneReader(): Promise<SceneReader> {
  scenes ??= openSceneReader();
  return scenes;
}

async function openSceneReader(): Promise<SceneReader> {
  const registry = registryDir();
  const wasmDir = join(REPO, "apps/site/dist/client/orbe-wasm");
  const wasm = (await import(pathToFileURL(join(wasmDir, "orbe_wasm.js")).href)) as {
    initSync(options: { module: Uint8Array }): void;
    Block: new () => { add(path: string, bytes: Uint8Array): void };
    sceneParts(block: unknown): string;
  };
  wasm.initSync({ module: readFileSync(join(wasmDir, "orbe_wasm_bg.wasm")) });
  const index = JSON.parse(readFileSync(join(registry, "index.json"), "utf8")) as {
    items: { name: string; version: string; url: string }[];
  };
  const rows = new Map<string, { version: string; url: string }[]>();
  for (const row of index.items) rows.set(row.name, [...(rows.get(row.name) ?? []), row]);
  const records = new Map<string, { type: string; title?: string; board?: string; files: { path: string; sha256: string }[] }>();
  for (const [name, list] of rows) {
    const newest = [...list].sort((a, b) => compareVersions(a.version, b.version)).at(-1);
    if (newest === undefined) continue;
    records.set(name, JSON.parse(readFileSync(join(registry, newest.url), "utf8")));
  }
  const partFiles: [string, Uint8Array][] = [];
  for (const [name, record] of records) {
    if (record.type !== "part") continue;
    const file = record.files.find((entry) => entry.path === "part.jsonc");
    if (file === undefined) continue;
    partFiles.push([`parts/${name}/part.jsonc`, readFileSync(join(registry, "files", file.sha256))]);
  }
  const cache = new Map<string, ListedPart[]>();
  return {
    parts(id) {
      const hit = cache.get(id);
      if (hit !== undefined) return hit;
      const record = records.get(id);
      if (record === undefined || record.type !== "block") throw new Error(`${id} is not a Block in the registry`);
      const block = new wasm.Block();
      for (const [path, bytes] of partFiles) block.add(path, bytes);
      for (const file of record.files) block.add(file.path, readFileSync(join(registry, "files", file.sha256)));
      const listed = JSON.parse(wasm.sceneParts(block)) as ListedPart[];
      cache.set(id, listed);
      return listed;
    },
    board(id) {
      const board = records.get(id)?.board;
      if (board === undefined) throw new Error(`${id} names no board`);
      return board;
    },
  };
}

/** How many wires a Block's scene lists. */
const sceneWires = (id: string) => (servedFile(id, "scene.jsonc").split('"wires": [')[1] ?? "").split(/^ {2}\]/m)[0]?.match(/^ {4}\[/gm)?.length ?? 0;

/** The Blocks with a card: each one, or the first of those that are the same on several boards. */
const cardIds = () => Object.keys(BLOCK_NOTES).filter((id) => blockIds().includes(id) && sameBlock(id)[0] === id);

/** What each card says under its name, by its Block's id: its boards, and its wires when each board's
 * scene lists as many. */
async function sceneFacts(): Promise<Record<string, string>> {
  const read = await sceneReader();
  const facts: Record<string, string> = {};
  for (const id of cardIds()) {
    const wires = new Set(sameBlock(id).map(sceneWires));
    const boards = sameBlock(id).map((each) => boardName(read.board(each), "").short);
    facts[id] = [...boards, ...(wires.size === 1 ? [wiresText(sceneWires(id))] : [])].join(" · ");
  }
  return facts;
}

let cachedSummaries: ReadonlyMap<string, string | undefined> | undefined;

/** Each Block's summary, from `orbe search --json`, which reads the registry this build wrote. */
function summaries(): ReadonlyMap<string, string | undefined> {
  if (cachedSummaries !== undefined) return cachedSummaries;
  const envelope = orbeJson(process.env.ORBE ?? "", ["search"]) as {
    data?: { groups?: { category: string; items: { id: string; description?: string }[] }[] };
  };
  const blocks = envelope.data?.groups?.find((group) => group.category === "blocks")?.items ?? [];
  cachedSummaries = new Map(blocks.map((row) => [row.id, row.description]));
  return cachedSummaries;
}

/** Sketch, scene and test files the Code view lists, from the record the page serves. */
function codePaths(id: string): string[] {
  return servedRecord(id)
    .files.map((file) => file.path)
    .filter((path) => path === "scene.jsonc" || path.startsWith("tests/") || /^firmware\/.+\.(?:ino|c|cpp|h)$/.test(path))
    .sort();
}

const VALUES: Record<string, Record<string, readonly string[]>> = {
  "nano-button-led": { r1: ["220 Ω"], r2: ["10 kΩ"], led1: ["red"], nano: ["button.ino.hex"] },
  "nano-led-fade": { r1: ["220 Ω"], led1: ["red"], nano: ["fade.ino.hex"] },
  "nano-buzzer": { rs: ["10 Ω"], rb: ["1 kΩ"], nano: ["tune.ino.hex"] },
  "nano-light-comparator": {
    rbot: ["2.2 kΩ"],
    rset: ["4.7 kΩ"],
    rhys: ["68 kΩ"],
    rled: ["220 Ω"],
    led1: ["red"],
    trim: ["10 kΩ", "position 0.5"],
    nano: ["light.ino.hex"],
  },
  "uno-button-led": { r1: ["220 Ω"], r2: ["10 kΩ"], led1: ["red"], uno: ["button.ino.hex"] },
};

async function hydrated(page: Page): Promise<void> {
  await page.waitForFunction(() => {
    for (const node of document.querySelectorAll("body *")) {
      if (Object.keys(node).some((key) => key.startsWith("__reactFiber") || key.startsWith("__reactContainer"))) return true;
    }
    return false;
  });
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(undefined)))));
}

/** A click that stays on this page must not ask the static host for a server function. */
async function noServerCall(page: Page, act: () => Promise<void>): Promise<void> {
  const title = await page.locator("h1").innerText();
  const urls: string[] = [];
  const errors: string[] = [];
  const onRequest = (request: { url: () => string }) => {
    if (/_serverFn|__tsr\//.test(request.url())) urls.push(request.url());
  };
  page.on("request", onRequest);
  page.on("pageerror", (error) => errors.push(error.message));
  await act();
  page.off("request", onRequest);
  expect(urls, "a navigation called a server function").toEqual([]);
  expect(errors, JSON.stringify(errors)).toEqual([]);
  await expect(page.locator("h1")).toHaveText(title);
  await expect(page.locator("body")).not.toContainText("Something went wrong");
}

/** What the page's cards say. */
async function cardFacts(page: Page): Promise<Record<string, string>> {
  return page
    .locator("[data-block]")
    .evaluateAll((cards) =>
      Object.fromEntries(
        cards.map((card) => [card.getAttribute("data-block"), card.querySelector("[data-testid=facts]")?.textContent]),
      ),
    );
}

function searchNames(query: string): string[] {
  return orbeJson(process.env.ORBE ?? "", ["search", ...query.split(" ")]).data?.parts?.map((part) => part.id) ?? [];
}

const PART_IDS = registryIds("part");
// Display parts join the browser sample once a release tag includes them.
const DISPLAY_CANDIDATES = ["oled-ssd1306-128x64", "lcd1602-i2c", "display-7seg-cc"] as const;
const BROWSER_PART_IDS = [
  "resistor-axial",
  "led-5mm",
  "trimmer-3362p",
  "esp32-devkitc-v4",
  "esp32s3-devkitc-1",
  "neopixel-stick-8",
  ...DISPLAY_CANDIDATES.filter((id) => PART_IDS.includes(id)),
];

// Parallel, so CI can shard groups. A describe that shares one page stays in default mode,
// and that whole describe stays on one shard.
test.describe.configure({ mode: "parallel" });

// Every part's page, view.json and referenced GLB are checked in Node through the viewer's own
// GLTFLoader, fromGltf and drawScene, without booting a WebGL page per part.
test("every part's page, view.json and GLB build with no viewer error", async ({ host }) => {
  expect(PART_IDS.length).toBeGreaterThan(0);
  const loader = new GLTFLoader();
  const models = new Map<string, Group | Error>();
  const consoleErrors: string[] = [];
  const realError = console.error;
  console.error = (...args: unknown[]) => {
    consoleErrors.push(args.map((arg) => String(arg)).join(" "));
  };
  try {
    for (const id of PART_IDS) {
      consoleErrors.length = 0;
      const pageResponse = await fetch(`${host.base}/orbe/parts/${id}/`);
      expect(pageResponse.ok, `${id} page answered ${pageResponse.status}`).toBe(true);
      const html = await pageResponse.text();
      expect(html, `${id} page error`).not.toContain("Something went wrong");
      expect(html, `${id} viewer errors element`).not.toContain('data-testid="errors"');
      expect(html, `${id} title`).toContain(servedRecord(id).title);

      const viewUrl = `/orbe/parts/${id}/view.json`;
      const viewResponse = await fetch(`${host.base}${viewUrl}`);
      expect(viewResponse.ok, `${id} ${viewUrl} answered ${viewResponse.status}`).toBe(true);
      const scene = (await viewResponse.json()) as SceneMessage;
      expect(scene.type, `${id} view.json type`).toBe("scene");
      expect(scene.instances.length, `${id} view.json instances`).toBeGreaterThan(0);

      for (const part of Object.values(scene.parts)) {
        if (part.model === null || models.has(part.model)) continue;
        const glbResponse = await fetch(`${host.base}${part.model}`);
        expect(glbResponse.ok, `${id} GLB ${part.model} answered ${glbResponse.status}`).toBe(true);
        const buffer = await glbResponse.arrayBuffer();
        const gltf = await loader.parseAsync(buffer, "");
        models.set(part.model, fromGltf(gltf, part.model));
      }

      const built = drawScene(scene, models);
      expect(built.errors, `${id} ${JSON.stringify(built.errors)}`).toEqual([]);
      expect(consoleErrors, `${id} ${JSON.stringify(consoleErrors)}`).toEqual([]);
      const ref = `@${id.replaceAll("-", "_")}`;
      const root = built.root.getObjectByName(ref);
      expect(root, `${id} missing ${ref}`).toBeDefined();
      let meshes = 0;
      root?.traverse((object) => {
        if (object instanceof Mesh) meshes += 1;
      });
      expect(meshes, `${id} has no mesh under ${ref}`).toBeGreaterThan(0);
    }
  } finally {
    console.error = realError;
  }
});

test("representative part pages draw with no viewer error", async ({ browser, host }) => {
  expect(BROWSER_PART_IDS.length).toBeGreaterThan(0);
  for (const id of BROWSER_PART_IDS) expect(PART_IDS, id).toContain(id);
  const context = await browser.newContext();
  const page = await context.newPage();
  const errors = collectLogs(page, "errors");
  for (const id of BROWSER_PART_IDS) {
    errors.length = 0;
    const response = await page.goto(`${host.base}/orbe/parts/${id}/`);
    expect(response?.ok(), id).toBe(true);
    const ref = `@${id.replaceAll("-", "_")}`;
    await page.waitForFunction(
      (name) => {
        if (document.querySelector("[data-testid='no-webgl']") !== null) return true;
        if (document.querySelector("[data-testid='errors']") !== null) return true;
        return window.orbeViewer?.get().scene.getObjectByName(name) !== undefined;
      },
      ref,
      { timeout: 60_000 },
    );
    expect(await page.locator('[data-testid="errors"]').count(), id).toBe(0);
    expect(errors, `${id} ${JSON.stringify(errors)}`).toEqual([]);
    if (id === "resistor-axial") {
      await expect(page.getByTestId("shown-at")).toHaveText("Shown at 220 Ω.");
      const sentence = await bodyText(page);
      expect(sentence, id).toContain("a value in ohm above 0, required");
      await expect(page.getByRole("heading", { name: "Settings" }), id).toBeVisible();
      expect(sentence, id).not.toContain("0 pΩ");
      const bands = await page.evaluate(() => {
        const root = window.orbeViewer.get().scene.getObjectByName("@resistor_axial");
        return ["band1-brown", "band2-black", "band3-orange", "band4-gold"].map((node) => {
          const mesh = root?.getObjectByName(node);
          const material = mesh?.material;
          return material && "color" in material ? `#${material.color.getHexString()}` : "";
        });
      });
      expect(bands, id).toEqual(["#d12b2b", "#d12b2b", "#6b3a1f", "#d4af37"]);
    }
    if (id === "led-5mm") await expect(page.getByTestId("shown-at")).toHaveCount(0);
    if (id === "trimmer-3362p") await expect(page.getByTestId("shown-at")).toHaveCount(0);
  }
  await context.close();
});

test.describe("docs", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let errors: string[] = [];
  let urls: string[] = [];

  test.beforeAll(async ({ browser, host }) => {
    ({ context, page, errors, urls } = await openTracked(browser, `${host.base}/orbe/`));
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("Docs says what it is for", { tag: "@vite-smoke" }, async () => {
    expect(await page.textContent("h1")).toBe("Docs");
    expect(await page.title()).toBe("Docs | Orbefab");
    const body = await bodyText(page);
    expect(body).toContain("Your agent runs orbe for you. This page is for the few things you do yourself.");
    for (const heading of ["Install", "Ask your agent", "If something goes wrong", "What orbe checks", "Privacy"]) {
      await expect(page.getByRole("heading", { name: heading, exact: true })).toBeVisible();
    }
  });

  test("Docs says what orbe counts and how to turn it off", async () => {
    await page.getByTestId("privacy").locator("summary").click();
    await expect(page.locator("#privacy")).toBeVisible();
    const text = (await page.locator("#privacy").textContent()) ?? "";
    for (const value of [
      "X-Orbe-Env",
      "linux, macos, windows or other",
      "x86_64, aarch64 or other",
      "add, search, part or other",
      "orbe 1.1.0 and older also send blocks",
      "claude, codex, gemini, cursor, copilot, opencode, other or none",
      "X-Orbe-Count",
      "It reads no IP address and keeps no ID.",
      "DO_NOT_TRACK=1",
      "ORBE_NO_COUNT=1",
      "except 0 or an empty value, which leaves the count on",
      "count.lock",
    ]) {
      expect(text, value).toContain(value);
    }
  });

  test("Docs says what orbe checks and links the parts", async () => {
    const checks = page.locator("#what-orbe-checks");
    await expect(checks.locator("p").first()).toHaveText(`${WHAT_IT_CHECKS} Parts lists them all.`);
    await expect(checks.getByRole("link", { name: "Parts" })).toHaveAttribute("href", "/orbe/parts/");
    await expect(checks.getByRole("link", { name: LIMITS.title })).toHaveAttribute("href", LIMITS.href);
  });

  test("Docs says the CLI is coming and shows no install command", async () => {
    await openFolds(page);
    const body = await bodyText(page);
    expect(INSTALL.test(body), body.match(INSTALL)?.[0] ?? "").toBe(false);
    await expect(page.getByTestId("cli-coming")).toHaveCount(1);
    await shot(page, "site-docs");
  });

  test("the header and footer are the shared ones", async () => {
    const header = page.locator("header");
    const links = (at: string) => page.locator(at).evaluateAll((links) => links.map((link) => [link.textContent, link.getAttribute("href")]));
    expect(await links("header nav a")).toEqual([...MENU.map(({ label, href }) => [label, href]), ["GitHub", "https://github.com/orbefab/orbe"]]);
    await expect(header.locator("[aria-current=page]")).toHaveText("Docs");
    await expect(header.locator("a").first()).toHaveAttribute("href", "/");
    expect(await header.innerText()).not.toMatch(/embedded/i);
    const footer = await page.locator("footer").innerText();
    expect(footer).toContain("© 2026 Orbefab");
    expect(footer).toContain("Open source under MIT or Apache-2.0.");
    expect(footer).not.toContain("unless a file says otherwise");
    expect(footer).not.toContain("not affiliated");
    expect(await links("footer a")).toEqual(FOOTER.flatMap((list) => list.links.map(({ label, href }) => [label, href])));
    expect(await bodyText(page)).not.toContain("Catalog @orbefab");
  });

  test("Docs logged no error", { tag: "@vite-smoke" }, () => {
    expect(errors, JSON.stringify(errors)).toEqual([]);
  });

  test("every file the page loads is under /orbe/", ({ host }) => {
    const origin = new URL(host.base).origin;
    const outside = urls.filter((url) => url.startsWith(`${origin}/`) && !new URL(url).pathname.startsWith("/orbe/"));
    expect(outside, JSON.stringify(outside)).toEqual([]);
  });

  test("the wordmark's font loads from /orbe/fonts/", () => {
    expect(urls.some((url) => url.endsWith("/orbe/fonts/Syne-VariableFont_wght.woff2"))).toBe(true);
  });
});

/** The names of a Block's pictures of the live view a page asks for, as they come. */
function scenePictures(page: Page): string[] {
  const asked: string[] = [];
  page.on("request", (request) => {
    const name = /\/scene-(?:dark|light)\.webp$/.exec(request.url());
    if (name !== null) asked.push(name[0].slice(1));
  });
  return asked;
}

/** The circuit in the picture is as large as the live view's camera frames it in the same box. */
async function pictureFits(page: Page, id: string): Promise<void> {
  const { width, height, size } = await page.getByTestId("block-stage").getByRole("img").evaluate((node) => {
    // `clientHeight` drops the part of a pixel, which the CSS keeps.
    const { width, height } = node.getBoundingClientRect();
    return { width, height, size: Number.parseFloat(getComputedStyle(node).backgroundSize) };
  });
  const [wide = 0, high = 0] = readScenes()[id] ?? [];
  const room = usable({ width, height });
  expect(size).toBeCloseTo(Math.min(room.width / wide, room.height / high), 0);
}

/** Says the tab is hidden, or shown again, as the browser does when another tab covers it. */
function setHidden(page: Page, hidden: boolean): Promise<void> {
  return page.evaluate((hidden) => {
    Object.defineProperty(document, "visibilityState", { configurable: true, value: hidden ? "hidden" : "visible" });
    document.dispatchEvent(new Event("visibilitychange"));
  }, hidden);
}

test("a Block's picture covers it while it loads, and a file that never comes ends in the picture", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: VIEW });
  let answer = () => {};
  const pack = new Promise<void>((done) => (answer = done));
  await context.route("**/assets/nano-button-led-*.txt", async (route) => {
    await pack;
    await route.continue();
  });
  await context.route("**/orbe-wasm/orbe_wasm_bg.wasm", () => {});
  const page = await context.newPage();
  // The page posts the Block to its Worker once every file is in, so after that the simulator is
  // all it waits for.
  await page.addInitScript(() => {
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
      if ((args[0] as { type?: string }).type === "open") document.documentElement.dataset.blockIn = "";
      (post as (...args: unknown[]) => void).apply(this, args);
    };
  });
  await page.clock.install();
  const asked = scenePictures(page);
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  const player = page.getByTestId("live-circuit");
  const stage = page.getByTestId("block-stage");
  await pictureFits(page, "nano-button-led");
  expect(asked).toEqual(["scene-light.webp"]);
  await expect(player).toHaveAttribute("data-player", "loading");
  await expect(stage.getByTestId("viewer")).toBeAttached();
  await expect(stage.locator("button").first()).toBeAttached();

  // Every point of the stage is the picture, and none of the viewer's controls takes the focus.
  const reached = await stage.evaluate((stage) => {
    const { left, top, width, height } = stage.getBoundingClientRect();
    const seen = new Set<string>();
    for (let x = 0.02; x < 1; x += 0.04) {
      for (let y = 0.02; y < 1; y += 0.04) seen.add(document.elementFromPoint(left + x * width, top + y * height)?.closest("[data-testid=viewer]") == null ? "the picture" : "the viewer");
    }
    const focused = [...stage.querySelectorAll("button")].filter((button) => {
      button.focus();
      return document.activeElement === button;
    });
    return { seen: [...seen], focused: focused.length };
  });
  expect(reached).toEqual({ seen: ["the picture"], focused: 0 });

  // The files arrive 20 s in and start the wait again, so 20 s more is not yet too long.
  await page.clock.fastForward(20_000);
  answer();
  await expect(page.locator("html[data-block-in]")).toBeAttached({ timeout: 30_000 });
  await page.clock.fastForward(20_000);
  await expect(player).toHaveAttribute("data-player", "loading");

  await page.clock.fastForward(30_000);
  await expect(player).toHaveAttribute("data-player", "failed");
  await expect(player.getByRole("img")).toBeVisible();
  await expect(player).toContainText("The circuit did not load, so this is a picture.");
  await expect(stage.getByTestId("viewer")).toHaveCount(0);

  await context.unrouteAll({ behavior: "ignoreErrors" });
  await player.getByRole("button", { name: "Try again" }).click();
  await expect(player).toHaveAttribute("data-player", /loading|live/);
  await context.close();
});

/** Holds the simulator back until the function it gives is called, with whether it comes at all. The
 * page's limit on a load that brings nothing is ten times as long, since a drawing with no graphics
 * card is slow. `card` is what the page finds when it asks for a graphics card, before it draws. */
async function holdSimulator(context: BrowserContext, card = true): Promise<(comes: boolean) => void> {
  await context.addInitScript((card) => {
    const read = WebGL2RenderingContext.prototype.getParameter;
    WebGL2RenderingContext.prototype.getParameter = function (this: WebGL2RenderingContext, name: number) {
      const asks = name === 0x9246 && !(this.canvas as HTMLCanvasElement).isConnected;
      return asks ? (card ? "A graphics card" : "SwiftShader") : read.call(this, name);
    };
    const plain = window.setTimeout.bind(window);
    window.setTimeout = ((run: () => void, ms?: number) => plain(run, ms === 30_000 ? 300_000 : ms)) as typeof window.setTimeout;
  }, card);
  let answer: (comes: boolean) => void = () => {};
  const held = new Promise<boolean>((done) => (answer = done));
  await context.route("**/orbe-wasm/orbe_wasm_bg.wasm", async (route) => ((await held) ? route.continue() : route.abort()));
  return answer;
}

/** The board shows in the place of its picture, and the page says that the simulator is to come. */
async function boardWaits(page: Page): Promise<void> {
  const player = page.getByTestId("live-circuit");
  await expect(player.getByRole("img")).toHaveCount(0, { timeout: 60_000 });
  await expect(page.getByTestId("starting")).toHaveText("Loading the simulator…");
  await expect(player).toHaveAttribute("data-player", "loading");
}

for (const [id, ref] of [["nano-button-led", "@btn1"], ["knob-dial", "@knob"]] as const) {
  test(`${id} shows before the simulator is in, turns, takes no press, and starts where a person left the view`, async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: { width: 416, height: 572 } });
    const answer = await holdSimulator(context);
    const page = await context.newPage();
    const errors = collectLogs(page, "errors");
    await instrument(page);
    await page.goto(`${host.base}/orbe/blocks/${id}/embed/`);
    await page.getByRole("button", { name: "Play the circuit" }).click();
    const starting = page.getByTestId("starting");
    await boardWaits(page);
    for (const gone of ["play", "chips", "probe"]) await expect(page.getByTestId(gone), gone).toHaveCount(0);
    await twoFrames(page);
    await shot(page, `starting-${id}`);

    const drawn = () => page.evaluate((ref) => window.orbeViewer?.get().scene.getObjectByName(ref).uuid as string, ref);
    const marks = () => page.evaluate(() => {
      let count = 0;
      window.orbeViewer?.get().scene.traverse((each: { name: string }) => (count += each.name.startsWith("mark:") ? 1 : 0));
      return count;
    });
    const board = await drawn();
    expect(await marks()).toBe(0);
    // A hand on the part, still and then dragging, and every key that opens something.
    const at = await pointOn(page, ref, "", true);
    const before = await cameraOf(page);
    // A turn that does not ease out ends with the hand.
    await page.evaluate(() => (window.orbeViewer.get().controls.enableDamping = false));
    await page.mouse.move(at.x, at.y);
    await page.mouse.down();
    await page.waitForTimeout(600);
    await expect(page.getByTestId("hover-label")).toHaveCount(0);
    await page.mouse.move(at.x + 40, at.y + 10, { steps: 4 });
    await page.mouse.up();
    for (const key of ["p", "c", "h", "Escape"]) await page.keyboard.press(key);
    await twoFrames(page);
    const left = await cameraOf(page);
    expect(moved(before, left)).toBeGreaterThan(5);
    // The page asks the Block to play by itself, as it always does.
    const sent = () => page.evaluate(() => window.orbeTrack?.sent);
    expect(await sent()).toEqual(["play"]);

    answer(true);
    await circuitLive(page);
    await waitState(page, "playing");
    await expect(starting).toHaveCount(0);
    await expect(page.getByTestId("play")).toBeVisible();
    await expect(page.getByTestId("probing")).toHaveCount(0);
    await twoFrames(page);
    // The same board, seen from the same place, and nothing a hand did before counts.
    expect(await drawn()).toBe(board);
    expect(moved(left, await cameraOf(page))).toBeLessThan(1e-6);
    expect(await page.evaluate(() => window.orbeViewer?.get().camera.view?.enabled === true)).toBe(false);
    expect(await sent()).toEqual(["play"]);
    await expect.poll(marks).toBeGreaterThan(0);
    await shot(page, `started-${id}`);
    const now = await pointOn(page, ref, "", true);
    await page.mouse.move(now.x, now.y);
    await page.mouse.down();
    await expect.poll(sent).toContain("press");
    await page.mouse.up();
    expect(errors, JSON.stringify(errors)).toEqual([]);
    await context.close();
  });
}

test("a board whose simulator never comes gives its place back to the picture", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 416, height: 572 } });
  const answer = await holdSimulator(context);
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/embed/`);
  await page.getByRole("button", { name: "Play the circuit" }).click();
  await boardWaits(page);
  answer(false);
  const player = page.getByTestId("live-circuit");
  await expect(player).toHaveAttribute("data-player", "failed", { timeout: 60_000 });
  await expect(player.getByRole("img")).toBeVisible();
  await expect(player).toContainText("The circuit did not load, so this is a picture.");
  for (const gone of ["viewer", "starting"]) await expect(page.getByTestId(gone), gone).toHaveCount(0);
  await context.unrouteAll({ behavior: "ignoreErrors" });
  await player.getByRole("button", { name: "Try again" }).click();
  await circuitLive(page);
  await context.close();
});

test("a Block keeps its picture until it runs with no graphics card, and when its stored scene is missing or broken", async ({ browser, host }) => {
  const changes: Record<string, (scene: string) => string | null> = {
    "no card": (scene) => scene,
    missing: () => null,
    "nothing built": (scene) => JSON.stringify({ ...JSON.parse(scene), built: undefined }),
    "no wires": (scene) => JSON.stringify({ ...JSON.parse(scene), built: { ...JSON.parse(scene).built, wires: null } }),
  };
  for (const [what, change] of Object.entries(changes)) {
    const context = await browser.newContext({ viewport: { width: 416, height: 572 } });
    const answer = await holdSimulator(context, what !== "no card");
    await context.route("**/assets/nano-button-led-*.txt", async (route) => {
      const response = await route.fetch();
      const files = new Map([...readPack(new Uint8Array(await response.body()))].map(([path, bytes]) => [path, Buffer.from(bytes)]));
      const scene = change((files.get(SCENE) as Buffer).toString("utf8"));
      if (scene === null) files.delete(SCENE);
      else files.set(SCENE, Buffer.from(scene));
      const list = JSON.stringify([...files].map(([path, bytes]) => [path, bytes.length]));
      await route.fulfill({ contentType: "text/plain", body: Buffer.concat([Buffer.from(`${list}\n`), ...files.values()]) });
    });
    const page = await context.newPage();
    await instrument(page);
    await page.goto(`${host.base}/orbe/blocks/nano-button-led/embed/`);
    await page.getByRole("button", { name: "Play the circuit" }).click();
    const player = page.getByTestId("live-circuit");
    await page.waitForFunction(() => window.orbeViewer !== undefined || (window.orbeTrack?.workers.length ?? 0) > 0);
    await page.waitForTimeout(1_500);
    await expect(player.getByRole("img"), what).toBeVisible();
    await expect(player, what).toContainText("Loading the circuit");
    answer(true);
    await circuitLive(page);
    await expect(player.getByRole("img"), what).toHaveCount(0);
    await waitState(page, "playing");
    expect(await page.evaluate(() => window.orbeViewer?.get().scene.getObjectByName("@btn1") !== undefined), what).toBe(true);
    await context.close();
  }
});

test("a circuit starts where its picture shows it, and the bar on a phone leaves it there", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 416, height: 900 } });
  const page = await context.newPage();
  // The page's own first moment with the circuit running, which a check from here would miss.
  await page.addInitScript(() => {
    new MutationObserver((_, observer) => {
      if (document.querySelector("[data-player=live]") === null) return;
      observer.disconnect();
      document.documentElement.dataset.startsMoved = String(window.orbeViewer?.get().camera.view?.enabled === true);
    }).observe(document, { attributeFilter: ["data-player"], childList: true, subtree: true });
  });
  await page.goto(`${host.base}/orbe/blocks/nano-keypad/`);
  await expect(page.locator("html")).toHaveAttribute("data-starts-moved", "false", { timeout: 60_000 });
  await page.waitForTimeout(2_000);
  expect(await page.evaluate(() => window.orbeViewer?.get().camera.view?.enabled === true)).toBe(false);
  await context.close();
});

test("a Block goes back to its picture when it does not load", async ({ browser, host }) => {
  // The 3D view's own chunk, whose name ends in an eight-letter hash, and not live-circuit's.
  for (const missing of [/\/assets\/live-[\w-]{8}\.js$/, "**/orbe-wasm/**"]) {
    const context = await browser.newContext();
    await context.route(missing, (route) => route.abort());
    const page = await context.newPage();
    await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
    const player = page.getByTestId("live-circuit");
    await expect(player, String(missing)).toHaveAttribute("data-player", "failed", { timeout: 30_000 });
    await expect(player.getByRole("img")).toBeVisible();
    await expect(player).toContainText("The circuit did not load, so this is a picture.");
    await expect(page.locator("h1")).toBeVisible();
    await context.close();
  }
});

test("a Block's page shows its picture and its files with no script, and its picture with no WebGL 2", async ({ browser, host }) => {
  const plain = await browser.newContext({ javaScriptEnabled: false });
  const still = await plain.newPage();
  await still.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await expect(still.getByTestId("live-circuit").getByRole("img")).toBeVisible();
  for (const path of codePaths("nano-button-led")) await expect(still.locator(`[data-testid="code-file"][data-path="${path}"] pre`)).toBeVisible();
  // Every button on the page needs the script.
  expect(await still.locator("button").evaluateAll((buttons) => buttons.filter((button) => button.checkVisibility()).length)).toBe(0);
  await plain.close();

  const context = await browser.newContext();
  await context.addInitScript(noWebgl2);
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  const player = page.getByTestId("live-circuit");
  await expect(player).toHaveAttribute("data-player", "no-webgl");
  await expect(player.getByRole("img")).toBeVisible();
  await expect(player).toContainText("Your browser can't show 3D here, so this is a picture.");
  await expect(player.getByRole("button")).toHaveCount(0);
  await context.close();
});

test("with no script, every kind of page shows its lists and its text", async ({ browser, host }) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/`);
  await expect(page.locator("#what-orbe-checks")).toContainText(WHAT_IT_CHECKS);
  await page.goto(`${host.base}/orbe/#privacy`);
  await expect(page.locator("#privacy")).toBeVisible();
  await page.goto(`${host.base}/orbe/blocks/`);
  await expect(page.locator("[data-block]")).toHaveCount(cardIds().length);
  for (const control of ['input[name="q"]', "select", "[aria-label=Board] button"]) await expect(page.locator(control).first()).toBeHidden();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await expect(page.getByRole("navigation", { name: "Board" }).getByRole("link")).toHaveCount(4);
  await expect(page.locator('[data-need="nano-board"]')).toBeVisible();
  await page.goto(`${host.base}/orbe/parts/`);
  await expect(page.locator('[data-part="led-5mm"]')).toBeVisible();
  await expect(page.locator('input[name="q"]')).toBeHidden();
  await page.locator('[data-section="Small parts"] summary').click();
  await expect(page.locator('[data-part="resistor-axial"]')).toBeVisible();
  await page.goto(`${host.base}/orbe/parts/led-5mm/`);
  await expect(page.locator("article").getByRole("img").or(page.locator("article img")).first()).toBeVisible();
  await expect(page.getByRole("heading", { name: "Ratings" })).toBeVisible();
  await context.close();
});

test.describe("parts search", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let errors: string[] = [];

  test.beforeAll(async ({ browser, host }) => {
    ({ context, page, errors } = await openTracked(browser, `${host.base}/orbe/parts/`));
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("the parts page lists every part without a query", async () => {
    const index = JSON.parse(readFileSync(join(registryDir(), "index.json"), "utf8")) as {
      items: { name: string; version: string; type: string; listed?: boolean }[];
    };
    const catalog = newestPerName(index.items).filter((row) => row.type === "part" && row.listed !== false).length;
    expect(await page.locator("[data-part]").count()).toBe(catalog);
    const groups = await page
      .locator("[data-section]")
      .evaluateAll((nodes) =>
        nodes.map((node) => ({ heading: node.querySelector("h2")?.textContent, name: node.getAttribute("data-section"), parts: node.querySelectorAll("[data-part]").length })),
      );
    expect(groups.map((group) => group.name)).toEqual([...PART_SECTIONS]);
    for (const { heading, name, parts } of groups) expect(heading?.replace(/\s+/g, "")).toBe(`${name}${parts}`.replace(/\s+/g, ""));
  });

  // The pictures are drawn at a release, so a part added since shows its card without one.
  test("a card shows its part's picture once one is drawn, and the pictures below the fold load lazily", async () => {
    const pictures = page.locator("[data-part] [data-testid=item-picture]");
    expect(await pictures.count()).toBeGreaterThan(0);
    expect(await pictures.count()).toBeLessThanOrEqual(await page.locator("[data-part]").count());
    const sources = await pictures.evaluateAll((nodes) =>
      nodes.map((node) => ({ part: node.closest("[data-part]")?.getAttribute("data-part"), src: node.getAttribute("src"), loading: node.getAttribute("loading") })),
    );
    for (const { part, src, loading } of sources) {
      expect(src).toBe(`/orbe/parts/${part}/picture.webp`);
      expect(loading).toBe("lazy");
    }
    const first = sources[0]?.src ?? "";
    const response = await page.request.get(new URL(first, page.url()).href);
    expect(response.status()).toBe(200);
    expect(response.headers()["content-type"]).toContain("image/webp");
  });

  test("a card says where the part is used", async () => {
    const line = (id: string) => page.locator(`[data-part="${id}"]`).textContent();
    expect(await page.locator("main")).toContainText("Real parts with their pins, ratings and 3D models.");
    expect(await line("led-5mm")).toContain(await blocksLine("led-5mm"));
    expect(await line("led-5mm")).not.toContain("led-5mm");
    expect(await line("resistor-axial")).toContain(await blocksLine("resistor-axial"));
    expect(await line("lm358-dip8")).toContain(await blocksLine("lm358-dip8"));
    expect(await line("nano-board")).toContain(await blocksLine("nano-board"));
    expect(await line("pin-header-1x19")).toContain("on the ESP32-DevKitC V4");
    expect(await line("pin-header-1x15")).toContain("on 2 boards");
    const unused = await page.locator("[data-part]").evaluateAll((nodes) => nodes.some((node) => (node.textContent ?? "").includes("in no Block yet") || (node.textContent ?? "").includes("Generic")));
    expect(unused).toBe(false);
  });

  for (const query of QUERIES) {
    test(`"${query}" finds what orbe search finds, in its order`, async () => {
      await page.fill('input[name="q"]', query);
      const shown = await page.locator("[data-part]").evaluateAll((items) => items.map((item) => (item as HTMLElement).dataset.part));
      const cli = searchNames(query);
      expect(JSON.stringify(shown), JSON.stringify({ shown, cli })).toBe(JSON.stringify(cli));
    });
  }

  test("a word for a whole group finds the group, and a word for a Block finds the Block", async () => {
    const parts = page.locator("[data-part]");
    await page.fill('input[name="q"]', "screens");
    const screens = await parts.count();
    expect(screens).toBeGreaterThan(5);
    await expect(page.getByTestId("count")).toHaveText(new RegExp(`^${screens} of \\d+ parts$`));
    await page.fill('input[name="q"]', "ntp");
    await expect(page.getByTestId("no-part")).toContainText("orbe does not have this part yet");
    await expect(page.locator('[data-block="devkitc-wifi-ntp-clock"]')).toBeVisible();
  });

  test("a word nothing matches says so, and leads on", async () => {
    await page.fill('input[name="q"]', "stepper");
    expect(searchNames("stepper")).toEqual([]);
    const answer = page.getByTestId("no-part");
    await expect(answer).toContainText("orbe does not have this part yet");
    await expect(answer.getByRole("link", { name: "Start a project" })).toHaveAttribute("href", "/#start");
    await answer.getByRole("button", { name: "See all parts" }).click();
    await expect(page.locator('input[name="q"]')).toHaveValue("");
    await expect(page.locator('[data-part="led-5mm"]')).toBeVisible();
    expect(new URL(page.url()).search).toBe("");
  });

  test("the query is in the URL", async () => {
    await page.fill('input[name="q"]', "led");
    expect(await page.evaluate(() => new URL(window.location.href).searchParams.get("q"))).toBe("led");
    await shot(page, "site-parts-search-led");
  });

  test("the parts page logged no error", () => {
    expect(errors, JSON.stringify(errors)).toEqual([]);
  });
});

test.describe("led-5mm", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let errors: string[] = [];
  let weight: () => Promise<Weight> = async () => ({ requests: 0, bytes: 0, gzip: 0, wasm: false });

  test.beforeAll(async ({ browser, host }) => {
    ({ context, page, errors, weight } = await openTracked(browser, `${host.base}/orbe/parts/led-5mm/`));
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@led_5mm") !== undefined, null, { timeout: 30_000 });
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("it lists its three files as downloads", async () => {
    const files = await page
      .locator('[data-testid="license-files"] a[download]')
      .evaluateAll((links) => links.map((link) => [link.textContent, link.getAttribute("href")]));
    const names = files.map(([path]) => path).sort();
    expect(names, JSON.stringify(files)).toEqual(["led-5mm.anchors.json", "led-5mm.glb", "part.jsonc"]);
  });

  test("the license box names the shared licence and lists no per-file column", async () => {
    const box = page.locator('[data-testid="license-files"]');
    await expect(box.locator("summary")).toContainText("MIT OR Apache-2.0");
    await expect(box.getByTestId("license-expression")).toHaveCount(0);
    await expect(box.locator("th", { hasText: "License" })).toHaveCount(0);
    await expect(box).not.toContainText("Registry record");
  });

  test("a download serves the file's bytes, by the record's SHA-256", async () => {
    const href = await page.locator('[data-testid="license-files"] a[download]', { hasText: /^part\.jsonc$/ }).getAttribute("href");
    const index = (await page.evaluate(async () => (await fetch("/orbe/r/index.json")).json())) as {
      items: { name: string; version: string; url: string }[];
    };
    const row = newestRow(index.items, "led-5mm");
    const download = await page.evaluate(
      async ({ href, url }) => {
        const record = await (await fetch(new URL(url, `${location.origin}/orbe/r/index.json`))).json();
        const bytes = new Uint8Array(await (await fetch(href)).arrayBuffer());
        const hex = [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
        return { hex, want: record.files.find((file: { path: string; sha256: string }) => file.path === "part.jsonc").sha256 };
      },
      { href, url: row.url },
    );
    expect(download.hex, JSON.stringify(download)).toBe(download.want);
  });

  test("it lists DigiKey with its checked date", async () => {
    const body = await bodyText(page);
    expect(/DigiKey\s*2026-11-08/.test(body), body.match(/Where to buy[\s\S]{0,120}/i)?.[0] ?? "").toBe(true);
  });

  test("it shows the ratings as names, with a link to its own datasheet", async () => {
    const section = page.locator("section", { has: page.getByRole("heading", { name: "Ratings" }) });
    await expect(section).toContainText("Current");
    await expect(section).toContainText("30 mA");
    const hrefs = await section.getByRole("link", { name: "Datasheet" }).evaluateAll((links) => links.map((link) => link.getAttribute("href")));
    expect(hrefs.length).toBeGreaterThan(0);
    expect(hrefs.every((href) => href?.endsWith("WP7113ID.pdf")), hrefs.join(" ")).toBe(true);
    const body = await bodyText(page);
    expect(body).not.toContain("Brightness is the average");
    expect(body).not.toContain("Absolute Maximum Ratings");
    expect(body).not.toContain("not affiliated");
    expect(body).not.toContain("No summary yet");
  });

  test("it links the Blocks that place it", async () => {
    const placing = await blocksPlacing("led-5mm");
    const place = await page.locator("dt", { hasText: /^Used in$/ }).locator("xpath=following-sibling::dd[1]").innerText();
    expect(place.trim()).toBe(placing.length === 1 ? "1 Block" : `${placing.length} Blocks`);
    const hrefs = await page.locator('[data-testid="used-in"] a').evaluateAll((links) => links.map((link) => link.getAttribute("href")).sort());
    expect(hrefs).toEqual(placing);
  });

  test("it shows what is not simulated", async () => {
    await expect(page.locator("section", { has: page.getByRole("heading", { name: "Not simulated" }) })).toContainText(/reverse breakdown/);
  });

  test("it shows no install command", async () => {
    const body = await bodyText(page);
    expect(INSTALL.test(body), body.match(INSTALL)?.[0] ?? "").toBe(false);
  });

  test("led-5mm's page logged no error", { tag: "@vite-smoke" }, async () => {
    await page.waitForTimeout(800);
    const loaded = await weight();
    console.log(`     led-5mm: ${loaded.requests} requests, ${loaded.bytes} bytes, ${loaded.gzip} gzipped`);
    await shot(page, "site-part-led-5mm");
    await page.locator('[data-testid="license-files"]').evaluate((box) => {
      box.setAttribute("open", "");
      box.scrollIntoView();
    });
    await shot(page, "site-part-led-5mm-files");
    expect(errors, JSON.stringify(errors)).toEqual([]);
  });
});

test("a released part's ratings link its own datasheet", async ({ page, host }) => {
  await page.goto(`${host.base}/orbe/parts/diode-1n4007/`);
  const hrefs = await page
    .locator("section", { has: page.getByRole("heading", { name: "Ratings" }) })
    .getByRole("link", { name: "Datasheet" })
    .evaluateAll((links) => links.map((link) => link.getAttribute("href")));
  expect(hrefs.length).toBeGreaterThan(0);
  expect(hrefs.every((href) => href?.endsWith("1n4001.pdf")), hrefs.join(" ")).toBe(true);
});

/** What `orbe part <id>` prints for each param, and after each rating's value, from the registry
 * the site serves, with no backticks. */
// `orbe part` reads a `parts/` copy beside it first, and the repo's own would be read in REPO,
// so it runs where there is none and prints the registry's card, as the site does.
const AWAY = mkdtempSync(join(tmpdir(), "orbe-site-part-"));

function partLines(id: string): { params: [string, string][]; notes: [string, string][] } {
  const text = execFileSync(process.env.ORBE ?? "", ["part", id], { cwd: AWAY, encoding: "utf8" }).replaceAll("`", "");
  const block = (head: string) => text.split(`\n${head}\n`)[1]?.split("\n\n")[0]?.split("\n") ?? [];
  const params = block("params")
    .filter((line) => line !== "  none")
    .map((line): [string, string] => {
      const at = line.indexOf(": ");
      return [line.slice(2, at), line.slice(at + 2)];
    });
  const notes = block("ratings")
    .filter((line) => line !== "  none")
    .map((line): [string, string] => {
      const [, name = "", note = ""] = /^ {2}(\S+) {2}(?:unrated|\S+ [^\s,]+)(.*)$/.exec(line) ?? [];
      return [name, note];
    });
  return { params, notes };
}

test("a part's settings and rating notes read as orbe part prints them", async ({ browser, host }) => {
  const page = await browser.newPage({ viewport: VIEW });
  for (const id of ["hc-sr501", "hc-sr04", "led-5mm", "thermistor-ntc-10k", "atmega328p-dip28", "resistor-axial", "tactile-switch-6mm"]) {
    await page.goto(`${host.base}/orbe/parts/${id}/`);
    const want = partLines(id);
    if (id === "tactile-switch-6mm") expect(want.params).toContainEqual(["bounce", "a value in s, \"5ms\" by default"]);
    const settings = page.locator("section", { has: page.getByRole("heading", { name: "Settings" }) });
    if (id.startsWith("hc-sr")) {
      await settings.scrollIntoViewIfNeeded();
      await shot(page, `site-part-${id}-settings`);
    }
    const shown = await settings
      .locator("tbody tr")
      .evaluateAll((rows) => rows.map((row) => [...row.querySelectorAll("td")].map((cell) => (cell as HTMLElement).innerText.split("\n")[0]?.trim())));
    expect(shown, id).toEqual(want.params);
    const ratings = page.locator("section", { has: page.getByRole("heading", { name: "Ratings" }) });
    const values = await ratings.locator("tbody tr").evaluateAll((rows) => rows.map((row) => (row.querySelectorAll("td")[1] as HTMLElement).innerText.trim()));
    expect(values.length, id).toBe(want.notes.length);
    want.notes.forEach(([name, note], index) => expect(values[index], `${id} ${name}`).toMatch(new RegExp(`${note.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`)));
  }
  await page.close();
});

test.describe("breadboard-830", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let errors: string[] = [];

  test.beforeAll(async ({ browser, host }) => {
    ({ context, page, errors } = await openTracked(browser, `${host.base}/orbe/parts/breadboard-830/`));
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@breadboard_830") !== undefined, null, { timeout: 30_000 });
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("it says holes in a strip are connected and hides the empty pin list", async () => {
    const holes = page.locator("section", { has: page.getByRole("heading", { name: "Holes" }) });
    await expect(holes).toContainText("Holes in a strip are connected.");
    await expect(holes.locator("tbody tr")).toHaveCount(0);
    await expect(page.getByRole("heading", { name: "Pins" })).toHaveCount(0);
    const body = await bodyText(page);
    expect(body).not.toMatch(/No pins yet|No params yet|No ratings yet|Nothing left out yet|No docs yet|No sellers yet|In no Block yet/);
  });

  test("breadboard-830's page logged no error", async () => {
    await page.waitForTimeout(800);
    await shot(page, "site-part-breadboard-830");
    expect(errors, JSON.stringify(errors)).toEqual([]);
  });
});

test.describe("nano-board", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let errors: string[] = [];

  test.beforeAll(async ({ browser, host }) => {
    ({ context, page, errors } = await openTracked(browser, `${host.base}/orbe/parts/nano-board/`));
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@nano_board.mcu") !== undefined, null, { timeout: 30_000 });
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("its pins are names, with no Reaches column", async () => {
    const pins = page.locator("section", { has: page.getByRole("heading", { name: "Pins" }) });
    await expect(pins).toContainText("D13");
    await expect(pins.getByRole("columnheader", { name: "Reaches" })).toHaveCount(0);
    expect(await bodyText(page)).not.toContain("not affiliated");
  });

  test("it lists the parts it is built from", async () => {
    expect(/Built from[\s\S]*CH340G/i.test(await bodyText(page))).toBe(true);
  });

  test("the Nano's page logged no error", async () => {
    await page.waitForTimeout(800);
    await shot(page, "site-part-nano-board");
    expect(errors, JSON.stringify(errors)).toEqual([]);
  });
});

test("the Uno's page links the clone schematic it is drawn from", async ({ page, host }) => {
  await page.goto(`${host.base}/orbe/parts/uno-board/`);
  await expect(page.locator("body")).toContainText("RobotDyn UNO R3 CH340G schematic");
});

test.describe("nano-button-led", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let errors: string[] = [];

  test.beforeAll(async ({ browser, host }) => {
    ({ context, page, errors } = await openTracked(browser, `${host.base}/orbe/blocks/nano-button-led/`));
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@btn1") !== undefined, null, { timeout: 120_000 });
    await circuitLive(page);
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("Code shows the sketch and the scene, and Copy copies the sketch", { tag: "@vite-smoke" }, async () => {
    await expect(page.locator('[data-testid="view-preview-panel"]')).toBeVisible();
    await expect(page.locator('[data-testid="view-code-panel"]')).toBeHidden();
    await page.locator('[data-testid="view-code"]').click();
    await expect(page.locator('[data-testid="view-code-panel"]')).toBeVisible();
    await expect(page.locator('[data-testid="view-preview-panel"]')).toBeHidden();
    const shown = await page.locator('[data-testid="code-file"]').evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-path")).sort());
    expect(shown).toEqual(codePaths("nano-button-led"));
    const file = page.locator('[data-testid="code-file"][data-path="firmware/button/button.ino"]');
    const scene = page.locator('[data-testid="code-file"][data-path="scene.jsonc"]');
    await page.getByRole("button", { name: "scene.jsonc" }).click();
    await expect(scene).toBeVisible();
    await expect(file).toBeHidden();
    await page.getByRole("button", { name: "button.ino" }).click();
    await expect(file).toBeVisible();
    await expect(scene).toBeHidden();
    const sketch = await file.locator("pre").textContent();
    await file.locator('[data-testid="copy"]').click();
    await expect(file.locator('[data-testid="copy"]')).toHaveText("Copied");
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(sketch);
    await page.locator('[data-testid="view-preview"]').click();
    await expect(page.locator('[data-testid="view-preview-panel"]')).toBeVisible();
  });

  test("it says the board, the wires and that the Block is tested", async () => {
    await expect(page.locator("h1")).toHaveText("Button and LED");
    await expect(page.getByTestId("about")).toHaveText("6 wires · tested in orbe");
    await expect(page.getByRole("navigation", { name: "Board" }).locator("[aria-current=page]")).toHaveText("Nano");
    await expect(page.getByTestId("cli-coming")).toBeVisible();
  });

  test("the Block's license box summarizes third-party licenses closed and shows the full expression when opened", async () => {
    const expression = servedRecord("nano-button-led").license;
    const summary = blockLicenseSummary(expression);
    const box = page.locator('[data-testid="license-files"]');
    await box.evaluate((fold) => ((fold as HTMLDetailsElement).open = false));
    await expect(box.locator("summary")).toContainText(summary);
    await expect(box.locator("summary")).not.toContainText("LGPL-2.1-or-later");
    await box.locator("summary").click();
    await expect(box).toHaveJSProperty("open", true);
    await expect(box.getByTestId("license-expression")).toHaveText(expression);
    await expect(box.locator("th", { hasText: "License" })).toHaveCount(0);
    const names = await box.locator("a[download]").allTextContents();
    expect(names.includes("firmware/NOTICE") && !names.includes("REUSE.toml"), JSON.stringify(names)).toBe(true);
    await box.locator("summary").click();
  });

  test("Space on the button in the list presses the button, and the window losing focus releases it", { tag: "@vite-smoke" }, async () => {
    await openInputs(page);
    const control = page.getByTestId("hold-to-press");
    await control.focus();
    await page.keyboard.down("Space");
    await waitGlow(page, true);
    expect(await ledGlow(page)).toBeGreaterThan(0.5);
    await page.evaluate(() => window.dispatchEvent(new Event("blur")));
    await waitGlow(page, false);
    expect(await ledGlow(page)).toBeLessThan(0.05);
    await page.keyboard.up("Space");
  });

  test("a hidden tab pauses the Block, and one the person paused stays paused", async () => {
    await waitState(page, "playing");
    await setHidden(page, true);
    await waitState(page, "paused");
    await setHidden(page, false);
    await waitState(page, "playing");
    await page.getByTestId("play").click();
    await waitState(page, "paused");
    await setHidden(page, true);
    await setHidden(page, false);
    const time = (await page.getByTestId("time").textContent()) ?? "";
    await page.waitForTimeout(300);
    await expect(page.getByTestId("state")).toHaveText("paused");
    await expect(page.getByTestId("time")).toHaveText(time);
    await page.getByTestId("play").click();
    await waitState(page, "playing");
  });

  test("an untrusted script click, with no key or pointer before it, presses briefly", async () => {
    await page.evaluate(() => (document.querySelector("[data-testid='hold-to-press']") as HTMLButtonElement).click());
    await waitGlow(page, true);
    await waitGlow(page, false);
  });

  test("a mouse click on the button in the list presses once, not twice", async () => {
    const holds = () => page.evaluate(() => window.orbeTrack?.sent.filter((cmd) => cmd === "press" || cmd === "release") ?? []);
    const before = (await holds()).length;
    await page.getByTestId("hold-to-press").click({ delay: 100 });
    // The browser's click after the pointer's release must not press again. The commands the
    // page sent count the presses, however late the LED's frames draw.
    await waitGlow(page, false);
    expect((await holds()).slice(before)).toEqual(["press", "release"]);
  });

  // A hidden page also pauses, which can leave the LED's last frame lit until the page shows again.
  test("hiding the page releases a hold", async () => {
    await page.getByTestId("hold-to-press").focus();
    await page.keyboard.down("Space");
    await waitGlow(page, true);
    await setHidden(page, true);
    await waitState(page, "paused");
    await setHidden(page, false);
    await waitGlow(page, false);
    await page.keyboard.up("Space");
    await waitState(page, "playing");
  });

  test("the session refused no command", async () => {
    expect(await page.locator('[data-testid="errors"]').count()).toBe(0);
  });

  test("the Block's page logged no error", { tag: "@vite-smoke" }, () => {
    expect(errors, JSON.stringify(errors)).toEqual([]);
  });
});

const FENCE = /^```[^\n]*\n([\s\S]*?)\n```[ \t]*$/gm;

/** The README's fenced code blocks, each as the page shows it in its own box. */
function expectedReadmeFences(id: string): string[] {
  return [...servedFile(id, "README.md").matchAll(FENCE)].map((match) => match[1] ?? "").filter((text) => !/orbe add|arduino-cli compile/.test(text));
}

function expectedReadmeParagraphs(id: string): string[] {
  return servedFile(id, "README.md")
    .replace(FENCE, "\n\n")
    .replace(/^# [^\n]*\n*/, "")
    .split(/\n\s*\n/)
    .map((paragraph) => paragraph.trim())
    .filter((paragraph) => paragraph !== "" && !paragraph.includes("orbe add"))
    .map((paragraph) =>
      paragraph
        .replace(/\[([^\]]+)\]\(([^)]+)\)|`([^`]+)`/g, (_match, text, _href, code) => code ?? text ?? "")
        .replace(/\s+/g, " ")
        .trim(),
    );
}

test("every Block page shows its README, its summary, its scene files and its values, and no install line", async ({ browser, host }) => {
  test.setTimeout(180_000);
  const context = await browser.newContext();
  const page = await context.newPage();
  for (const id of blockIds()) {
    const path = `/orbe/blocks/${id}/`;
    await page.goto(`${host.base}${path}`);
    await expect(page.locator("h1"), path).toHaveText(shortTitle(servedRecord(id).title));
    await openFolds(page);
    const summary = summaries().get(id);
    if (summary === undefined) await expect(page.getByTestId("summary"), path).toHaveCount(0);
    else await expect(page.getByTestId("summary"), path).toHaveText(summary);
    const body = await bodyText(page);
    const readme = await page.getByTestId("readme").innerText();
    const paragraphs = (await page.getByTestId("readme").locator("p").allInnerTexts()).map((text) => text.replace(/\s+/g, " ").trim());
    const expected = expectedReadmeParagraphs(id);
    expect(expected.length, path).toBeGreaterThan(0);
    expect(paragraphs, path).toEqual(expected);
    expect(await page.getByTestId("readme").locator("pre").allInnerTexts(), path).toEqual(expectedReadmeFences(id));
    expect(
      !body.includes("Install it into a project") &&
        !readme.includes("LGPL AVR") &&
        !readme.includes("490 Hz") &&
        !(id === "nano-light-comparator" && (readme.includes("4.76 V") || !readme.includes("2.52 V") || !readme.includes("orbe set light 10"))) &&
        !INSTALL.test(body),
      `${path} ${body.match(INSTALL)?.[0] ?? ""}`,
    ).toBe(true);
    await page.locator('[data-testid="view-code"]').click();
    const shown = await page.locator('[data-testid="code-file"]').evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-path")).sort());
    expect(shown, id).toEqual(codePaths(id));
    const placed = (await sceneReader()).parts(id);
    const refs = placed.map((part) => part.ref);
    const listed = await page.locator('[data-testid="scene-parts"] li[data-ref]').evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-ref")));
    expect(listed, id).toEqual(refs);
    for (const [ref, texts] of Object.entries(VALUES[id] ?? {})) {
      const row = await page.locator(`[data-testid="scene-parts"] li[data-ref="${ref}"]`).innerText();
      for (const text of texts) expect(row, `${id} ${ref}`).toContain(text);
      expect(row, `${id} ${ref}`).not.toContain(placed.find((part) => part.ref === ref)?.part ?? "missing-type");
    }
    await expect(page.locator("details summary", { hasText: "brings" }), id).toHaveCount(0);
    await expect(page.getByText("See them on the board's page"), id).toHaveCount(0);
    expect(await bodyText(page), id).not.toContain("parts.lock");
    await expect(page.locator('[data-testid="license-files"] summary'), id).toContainText(
      blockLicenseSummary(servedRecord(id).license),
    );
    await expect(page.locator('[data-testid="license-files"] [data-testid="license-expression"]'), id).toHaveText(
      servedRecord(id).license,
    );
  }
  await context.close();
});

test("the Blocks page starts with four Blocks, then shows every Block in its group once, with its boards and its wires", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/`);
  await expect(page.locator("main")).toContainText("Working example circuits. Run one here, or have your agent change it.");
  expect(await page.getByTestId("chosen").locator("a").evaluateAll((links) => links.map((link) => link.getAttribute("href")))).toEqual(
    CHOSEN_BLOCKS.map((id) => `/orbe/blocks/${id}/`),
  );
  for (const { id, name } of BLOCK_GROUPS) await expect(page.locator(`#${id} h2`)).toHaveText(name);
  expect(await cardFacts(page)).toEqual(await sceneFacts());
  await context.close();
});

test.describe("Blocks search", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let errors: string[] = [];
  const found = () => page.locator("[data-block]").evaluateAll((cards) => cards.map((card) => card.getAttribute("data-block")));
  const search = (text: string) => page.getByRole("searchbox", { name: "Search the Blocks" }).fill(text);
  const pick = (board: string) => page.getByRole("group", { name: "Board" }).getByRole("button", { name: board, exact: true }).click();

  test.beforeAll(async ({ browser, host }) => {
    ({ context, page, errors } = await openTracked(browser, `${host.base}/orbe/blocks/`));
    await hydrated(page);
  });

  test.beforeEach(async () => {
    await search("");
    await pick("All");
    await page.getByRole("combobox", { name: "Kind of Block" }).selectOption("");
  });

  test.afterAll(async () => {
    await context?.close();
  });

  for (const [words, first] of [
    ["oled", "nano-oled"],
    ["p2n2222a", "nano-buzzer"],
  ] as const) {
    test(`"${words}" finds a Block for it first`, async () => {
      await search(words);
      const ids = await found();
      expect(ids[0]).toBe(first);
      expect(new Set(ids).size).toBe(ids.length);
      await expect(page.getByTestId("count")).toHaveText(`${ids.length} for “${words}”`);
      await expect(page.getByTestId("chosen")).toHaveCount(0);
    });
  }

  test("a board leads each card to its page on that board, and a kind keeps one group", async () => {
    await pick("ESP32-S3");
    const read = await sceneReader();
    for (const id of await found()) expect(boardName(read.board(id ?? ""), "").kind, id ?? "").toBe("esp32-s3");
    await expect(page.locator('[data-block="devkitc-button-led"] a')).toHaveAttribute("href", "/orbe/blocks/devkitc-button-led/");
    await page.getByRole("combobox", { name: "Kind of Block" }).selectOption("Screens");
    await expect(page.locator("main h2")).toHaveText(["Screens"]);
    expect(await found()).toContain("devkitc-oled-sh1106");
  });

  test("the address holds the search and the filters, and opens on them", async () => {
    await search("oled");
    await pick("ESP32-S3");
    await page.getByRole("combobox", { name: "Kind of Block" }).selectOption("Screens");
    expect(new URL(page.url()).search).toBe("?q=oled&board=esp32-s3&kind=screens");
    const ids = await found();
    expect(ids).toEqual(["devkitc-oled-sh1106"]);
    await page.reload();
    await expect(page.locator("[data-block]")).toHaveCount(ids.length);
    await expect(page.getByRole("searchbox")).toHaveValue("oled");
    await expect(page.getByRole("button", { name: "ESP32-S3", exact: true })).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("combobox")).toHaveValue("screens");
  });

  test("a Block only another board has is one click away", async () => {
    await search("keypad");
    await pick("ESP32-S3");
    const answer = page.getByTestId("no-block");
    await expect(answer).toContainText("No Block for “keypad” on ESP32-S3 yet");
    await expect(answer).toContainText("There is one for Arduino. Your agent can adapt it to your board.");
    await answer.getByRole("button", { name: "Show it" }).click();
    expect(await found()).toEqual(["nano-keypad"]);
    expect(new URL(page.url()).search).toBe("?q=keypad");
  });

  test("the switch and the list of kinds can be read and pressed on a small phone, in larger text too", async () => {
    const kinds = page.getByRole("combobox", { name: "Kind of Block" });
    const before = page.viewportSize() ?? VIEW;
    const browser = await context.newCDPSession(page);
    const textSize = (standard: number) => browser.send("Page.setFontSizes", { fontSizes: { standard } });
    for (const size of [16, 24]) {
      await textSize(size);
      await expect.poll(() => page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe(`${size}px`);
      for (const width of [320, 360, 400]) {
        const at = `${width} px, text ${size}`;
        await page.setViewportSize({ width, height: 800 });
        // The room for the text in the box, and what its longest choice takes.
        const { room, longest, height, right } = await kinds.evaluate((select: HTMLSelectElement) => {
          const { font, paddingLeft, paddingRight } = getComputedStyle(select);
          const pen = document.createElement("canvas").getContext("2d") as CanvasRenderingContext2D;
          pen.font = font;
          const longest = Math.max(...[...select.options].map(({ text }) => pen.measureText(text).width));
          return {
            room: select.clientWidth - Number.parseFloat(paddingLeft) - Number.parseFloat(paddingRight),
            longest,
            height: select.clientHeight,
            right: select.getBoundingClientRect().right,
          };
        });
        expect(room, at).toBeGreaterThanOrEqual(longest);
        expect(height, at).toBeGreaterThanOrEqual(40);
        // Both end where the search box does, inside the page's margin.
        const column = await page.getByRole("searchbox", { name: "Search the Blocks" }).evaluate((box) => box.getBoundingClientRect().right);
        const boards = await page.getByRole("group", { name: "Board" }).evaluate((group) => group.getBoundingClientRect().right);
        expect(right, at).toBeLessThanOrEqual(column + 0.5);
        expect(boards, at).toBeLessThanOrEqual(column + 0.5);
        for (const name of ["All", "Arduino", "ESP32", "ESP32-S3"]) {
          const button = page.getByRole("group", { name: "Board" }).getByRole("button", { name, exact: true });
          const box = await button.boundingBox();
          expect(box !== null && box.x >= 0 && box.x + box.width <= width && box.width >= 40 && box.height >= 32, `${name} at ${at}: ${JSON.stringify(box)}`).toBe(true);
          expect(await button.evaluate((node) => node.scrollWidth <= node.clientWidth), `${name} at ${at}`).toBe(true);
        }
      }
    }
    await textSize(16);
    await browser.detach();
    await page.setViewportSize(before);
  });

  test("a small typo offers the word it may have meant, and shows its Blocks only when asked", async () => {
    await search("buzer");
    const answer = page.getByTestId("no-block");
    await expect(answer).toContainText("No Block for “buzer” yet");
    await expect(answer.getByRole("link", { name: "Start a project" })).toBeVisible();
    expect(await found()).toEqual([]);
    await answer.getByRole("button", { name: "Did you mean “buzzer”?" }).click();
    expect((await found())[0]).toBe("nano-buzzer");
    await expect(page.getByTestId("count")).toHaveText(/^\d+ for “buzzer”$/);
    expect(new URL(page.url()).search).toBe("?q=buzzer");
    for (const words of ["wired", "solar"]) {
      await search(words);
      await expect(answer).toContainText(`No Block for “${words}” yet`);
      await expect(answer.getByRole("button", { name: "Did you mean" })).toHaveCount(0);
    }
    await search("wired");
    await expect(answer.getByRole("link", { name: "DS18B20" })).toHaveAttribute("href", "/orbe/parts/ds18b20/");
  });

  test("Wi-Fi on an Arduino says those boards have none, and shows the ones that do", async () => {
    await pick("Arduino");
    await page.getByRole("combobox", { name: "Kind of Block" }).selectOption("Wi-Fi");
    const answer = page.getByTestId("no-block");
    await expect(answer).toContainText(/An Arduino Nano or Uno has no Wi-Fi\. There are \d+ for ESP32 and ESP32-S3, which have it\./);
    await expect(answer).not.toContainText("adapt");
    // A browser breaks a line at a hyphen, so the word is kept whole at every phone width.
    const before = page.viewportSize() ?? VIEW;
    for (let width = 320; width <= 430; width += 5) {
      await page.setViewportSize({ width, height: 800 });
      const lines = await answer.evaluate((node) => {
        const texts = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
        const lines: number[] = [];
        while (texts.nextNode()) {
          const text = texts.currentNode as Text;
          for (const { index } of text.data.matchAll(/Wi-Fi/g)) {
            const range = document.createRange();
            range.setStart(text, index);
            range.setEnd(text, index + "Wi-Fi".length);
            lines.push(new Set([...range.getClientRects()].map(({ top }) => top)).size);
          }
        }
        return lines;
      });
      expect(lines, `${width} px`).toEqual([1, 1]);
    }
    await page.setViewportSize(before);
    await answer.getByRole("button", { name: "Show them" }).click();
    expect((await found())[0]).toBe("devkitc-wifi-ntp-clock");
  });

  test("a word nothing matches leads to a project, and back to every Block", async () => {
    await search("submarine");
    const answer = page.getByTestId("no-block");
    await expect(answer).toContainText("Tell your agent what you want to build. It can start from the parts orbe has.");
    await expect(answer.getByRole("link", { name: "Start a project" })).toHaveAttribute("href", "/#start");
    await answer.getByRole("button", { name: "See all Blocks" }).click();
    await expect(page.locator("[data-block]")).toHaveCount(cardIds().length);
    expect(new URL(page.url()).search).toBe("");
  });

  test("the Blocks page logged no error", () => {
    expect(errors, JSON.stringify(errors)).toEqual([]);
  });
});

test("each Block's page lists every part of its scene once, with its count, and leads to its other boards", async ({ host }) => {
  const read = await sceneReader();
  for (const id of blockIds()) {
    const html = await (await fetch(`${host.base}/orbe/blocks/${id}/`)).text();
    const attribute = (tag: string, name: string) => new RegExp(` ${name}="([^"]*)"`).exec(tag)?.[1] ?? "";
    const rows = (html.match(/<li [^>]*data-need="[^>]*>/g) ?? []).map((tag) => ({
      part: attribute(tag, "data-need"),
      count: Number(attribute(tag, "data-count")),
      refs: attribute(tag, "data-refs").split(" ").filter(Boolean),
    }));
    const parts = rows.filter((row) => row.part !== "wires");
    for (const { part, count, refs } of parts) expect(refs.length, `${id} ${part}`).toBe(count);
    const listed = parts.flatMap(({ part, refs }) => refs.map((ref) => `${ref} ${part}`)).sort();
    expect(listed, id).toEqual(read.parts(id).map(({ ref, part }) => `${ref} ${part}`).sort());
    // orbe simulates no part of the scene that nothing is wired to, and nobody needs to buy it.
    expect(servedFile(id, "scene.jsonc"), id).not.toContain("not_simulated");
    const also = /data-testid="also"[^>]*>([^<]*)</.exec(html)?.[1] ?? null;
    expect(also, id).toBe(alsoNeeds(id));
    const wires = rows.filter((row) => row.part === "wires").reduce((sum, { count }) => sum + count, 0);
    expect(wires, id).toBe(sceneWires(id));
    const boards = sameBlock(id).length > 1 ? sameBlock(id) : [];
    const nav = /<nav aria-label="Board".*?<\/nav>/s.exec(html)?.[0] ?? "";
    expect([...nav.matchAll(/href="([^"]*)"/g)].map(([, href]) => href), id).toEqual(boards.map((each) => `/orbe/blocks/${each}/`));
  }
});

// The pictures are drawn at a release, so a Block added or changed since shows its card without one.
test("a card on the Blocks page shows its Block's picture once one is drawn, and the pictures below the fold load lazily", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/`);
  const pictures = page.locator("[data-block] [data-testid=item-picture]");
  expect(await pictures.count()).toBeGreaterThan(0);
  expect(await pictures.count()).toBeLessThanOrEqual(await page.locator("[data-block]").count());
  const sources = await pictures.evaluateAll((nodes) =>
    nodes.map((node) => ({ block: node.closest("[data-block]")?.getAttribute("data-block"), src: node.getAttribute("src"), loading: node.getAttribute("loading") })),
  );
  for (const { block, src, loading } of sources) {
    expect(src).toBe(`/orbe/blocks/${block}/small.webp`);
    expect(loading).toBe("lazy");
  }
  for (const src of await page.getByTestId("chosen").getByTestId("item-picture").evaluateAll((nodes) => nodes.map((node) => node.getAttribute("src")))) {
    expect(src).toMatch(/^\/orbe\/blocks\/[a-z0-9-]+\/picture\.webp$/);
  }
  const response = await page.request.get(new URL(sources[0]?.src ?? "", page.url()).href);
  expect(response.status()).toBe(200);
  expect(response.headers()["content-type"]).toContain("image/webp");
  await context.close();
});

// The repo's speed floors are CI's measure of each Block's session, so a page says a Block's speed
// only when its floor is under real time.
test("a Block below real time says its speed on its page, and a Block at real time says none", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-dc-motor-mosfet/`);
  await openFolds(page);
  await expect(page.locator("[data-speed]")).toHaveText(/^In orbe it plays at 0\.\d+x real time\.$/);
  await page.goto(`${host.base}/orbe/blocks/nano-led-fade/`);
  await expect(page.locator("[data-speed]")).toHaveCount(0);
  await context.close();
});

/** Width and height of a JPEG, from its frame header. */
function jpegSize(bytes: Buffer): { width: number; height: number } {
  expect(bytes.readUInt16BE(0), "a JPEG starts with FFD8").toBe(0xffd8);
  for (let at = 2; at < bytes.length; at += 2 + bytes.readUInt16BE(at + 2)) {
    const marker = bytes[at + 1] ?? 0;
    if (marker >= 0xc0 && marker <= 0xc3) return { height: bytes.readUInt16BE(at + 5), width: bytes.readUInt16BE(at + 7) };
  }
  throw new Error("the JPEG has no frame");
}

test("a link to a Block shows its own picture, and a link to another page the mark", async ({ host }) => {
  const read = async (path: string) => (await fetch(`${host.base}${path}`)).text();
  const content = (html: string, name: string) => new RegExp(`<meta (?:property|name)="${name}" content="([^"]*)"`).exec(html)?.[1];
  const block = await read("/orbe/blocks/nano-button-led/");
  const picture = "/orbe/blocks/nano-button-led/link.jpg";
  expect(content(block, "og:image")).toBe(`https://orbefab.com${picture}`);
  expect(content(block, "twitter:card")).toBe("summary_large_image");
  const response = await fetch(`${host.base}${picture}`);
  expect(response.headers.get("content-type")).toContain("image/jpeg");
  expect(jpegSize(Buffer.from(await response.arrayBuffer()))).toEqual({ width: 1200, height: 630 });
  const parts = await read("/orbe/parts/");
  expect(content(parts, "og:image")).toBe("https://orbefab.com/orbe/logo.png");
  expect(content(parts, "twitter:card")).toBe("summary");
});

test("an agent finds each page in Markdown, from its HTML and from its headers", async ({ host }) => {
  for (const [path, words] of [
    ["/orbe/blocks/nano-button-led/", ["# Button and LED on a Nano", "tactile-switch-6mm"]],
    ["/orbe/parts/led-5mm/", ["# ", "WP7113ID"]],
  ] as const) {
    const page = await fetch(`${host.base}${path}`);
    expect(await page.text(), path).toContain(`<link rel="alternate" type="text/markdown" href="${path}index.md"`);
    const link = page.headers.get("link") ?? "";
    expect(link, path).toContain(`<${path}index.md>; rel="alternate"; type="text/markdown"`);
    expect(link, path).toContain('</orbe/llms.txt>; rel="describedby"; type="text/plain"');
    const markdown = await fetch(`${host.base}${path}index.md`);
    expect(markdown.status, path).toBe(200);
    expect(markdown.headers.get("content-type"), path).toContain("text/markdown");
    const text = await markdown.text();
    for (const word of words) expect(text, path).toContain(word);
    expect(text, path).not.toMatch(INSTALL);
  }
  for (const path of ["/orbe/", "/orbe/blocks/", "/orbe/parts/"]) {
    expect((await fetch(`${host.base}${path}`)).headers.get("link"), path).toContain("</orbe/llms.txt>");
  }
});

test("no page scrolls sideways or cuts a word from 320 px up", async ({ browser, host }) => {
  test.setTimeout(120_000);
  const context = await browser.newContext();
  const page = await context.newPage();
  // The circuit and the 3D model fit the box they get, so this looks at the page around them.
  await context.route("**/orbe-wasm/**", (route) => route.abort());
  for (const path of ["/orbe/", "/orbe/blocks/", "/orbe/parts/", "/orbe/parts/?q=wifi", "/orbe/blocks/?q=dht22", "/orbe/blocks/?q=keypad&board=esp32-s3", "/orbe/blocks/nano-battery/", "/orbe/parts/hc-sr04/", "/orbe/blocks/devkitc-wifi-bmp280-poster/"]) {
    await page.goto(`${host.base}${path}`);
    await openFolds(page);
    for (const width of [320, 390, 820, 1280]) {
      await page.setViewportSize({ width, height: 800 });
      const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      expect(wide, `${path} at ${width}`).toBeLessThanOrEqual(0);
      // A box that hides what runs over its side cuts text. One that scrolls does not. The 3D view's
      // canvas is no text: it is 300 px wide and empty until the view sizes it, and takes a new
      // width a frame after its box does.
      const cutOff = await page.locator("main *").evaluateAll((nodes) =>
        nodes
          .filter((node) => node.querySelector(":scope > div > canvas") === null)
          .filter((node) => node.scrollWidth > node.clientWidth + 1 && ["hidden", "clip"].includes(getComputedStyle(node).overflowX) && node.clientWidth > 1)
          .map((node) => node.outerHTML.slice(0, 120)),
      );
      expect(cutOff, `${path} at ${width}`).toEqual([]);
    }
  }
  await context.close();
});

test("a part that only sits inside a board names that board and is noindex when unlisted", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/parts/usb-mini-b/`);
  expect(await page.locator('meta[name="robots"]').getAttribute("content")).toBe("noindex");
  const value = await page.locator("dt", { hasText: /^On boards$/ }).locator("xpath=following-sibling::dd[1]").innerText();
  expect(value.trim()).toBe("Nano (CH340 clone)");
  expect(await page.locator('[data-testid="used-in"]').count()).toBe(0);
  const href = await page.locator('[data-testid="on-boards"] a').getAttribute("href");
  expect(href).toBe("/orbe/parts/nano-board/");
  await context.close();
});

test("a long hash and the code view stay inside a phone width", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const page = await context.newPage();
  const fits = () => page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1);
  await page.goto(`${host.base}/orbe/parts/led-5mm/`);
  await page.locator('[data-testid="license-files"] summary').click();
  expect(await fits(), "led-5mm").toBe(true);
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await page.locator('[data-testid="license-files"] summary').click();
  expect(await fits(), "nano-button-led files").toBe(true);
  await page.locator('[data-testid="view-code"]').click();
  expect(await fits(), "nano-button-led code").toBe(true);
  await context.close();
});

test("a same-page hash stays on the page, including a second click and a page opened on the hash", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/#files`);
  await hydrated(page);
  await expect(page.getByTestId("license-files")).toHaveJSProperty("open", true);
  await expect(page.locator("#files")).toBeVisible();
  await expect(page.locator('a[href="#files"]')).toHaveCount(0);

  await page.goto(`${host.base}/orbe/parts/led-5mm/`);
  await hydrated(page);
  const used = page.locator('a[href="#used"]');
  await noServerCall(page, async () => {
    await used.click();
    await used.click();
  });
  await expect(page.locator("#used")).toBeVisible();

  await page.goto(`${host.base}/orbe/parts/led-0603/`);
  await hydrated(page);
  const boards = page.locator('a[href="#boards"]');
  await noServerCall(page, async () => {
    await boards.click();
    await boards.click();
  });
  await expect(page.locator("#boards")).toBeVisible();

  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await hydrated(page);
  const urls: string[] = [];
  const errors: string[] = [];
  page.on("request", (request) => {
    if (/_serverFn|__tsr\//.test(request.url())) urls.push(request.url());
  });
  page.on("pageerror", (error) => errors.push(error.message));
  await openFolds(page);
  await page.locator('a[href="/orbe/parts/led-5mm/"]').first().click();
  await page.waitForURL(/\/orbe\/parts\/led-5mm\/$/);
  await expect(page.locator("h1")).toHaveText(servedRecord("led-5mm").title);
  await hydrated(page);
  await openFolds(page);
  await page.locator('a[href="/orbe/blocks/nano-button-led/"]').first().click();
  await page.waitForURL(/\/orbe\/blocks\/nano-button-led\/$/);
  await expect(page.locator("h1")).toHaveText("Button and LED");
  expect(urls, JSON.stringify(urls)).toEqual([]);
  expect(errors, JSON.stringify(errors)).toEqual([]);
  await expect(page.locator("body")).not.toContainText("Something went wrong");
  await context.close();
});

test("a touch drag on empty stage space does not press the button", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true });
  const page = await context.newPage();
  const errors = collectLogs(page, "errors");
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@btn1") !== undefined, null, { timeout: 30_000 });
  await circuitLive(page);
  await waitState(page, "playing");
  await waitGlow(page, false);
  const spot = await page.evaluate(() => {
    const canvas = document.querySelector("canvas");
    if (canvas === null) return null;
    canvas.scrollIntoView({ block: "center" });
    const rect = canvas.getBoundingClientRect();
    const candidates = [
      [rect.left + 24, rect.bottom - 28],
      [rect.right - 28, rect.bottom - 28],
      [rect.left + rect.width * 0.5, rect.top + rect.height * 0.72],
    ];
    for (const [x, y] of candidates) {
      if (document.elementFromPoint(x, y) === canvas) return { x, y };
    }
    return null;
  });
  if (spot === null) throw new Error("no empty canvas point");
  const touchAction = await page.evaluate(() => ({
    box: getComputedStyle(document.querySelector('[data-testid="viewer"]')!).touchAction,
    canvas: getComputedStyle(document.querySelector("canvas")!).touchAction,
  }));
  expect(touchAction).toEqual({ box: "pan-y", canvas: "pan-y" });
  const before = await page.evaluate(() => window.orbeViewer.get().camera.position.toArray() as number[]);
  // The hint shows for 1.6 s, and a slow page can take longer than that to reach the check below,
  // so record it when it appears.
  await page.evaluate(() => {
    const seen = window as unknown as { hintSeen?: string };
    new MutationObserver(() => {
      const text = document.querySelector("[data-testid=gesture-hint]")?.textContent;
      if (text) seen.hintSeen = text;
    }).observe(document.body, { childList: true, subtree: true, characterData: true });
  });
  const session = await context.newCDPSession(page);
  await session.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ ...spot, id: 1 }] });
  for (let step = 1; step <= 6; step += 1) {
    await session.send("Input.dispatchTouchEvent", {
      type: "touchMove",
      touchPoints: [{ x: spot.x + step * 18, y: spot.y - step * 12, id: 1 }],
    });
  }
  await page.waitForTimeout(200);
  expect(await ledGlow(page)).toBeLessThan(0.05);
  const after = await page.evaluate(() => window.orbeViewer.get().camera.position.toArray() as number[]);
  expect(
    before.every((value, index) => Math.abs(value - (after[index] ?? value)) < 0.5),
    JSON.stringify({ before, after }),
  ).toBe(true);
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { hintSeen?: string }).hintSeen))
    .toBe("Use two fingers to turn the view");
  await session.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  // The bar is one row on a phone, the full screen button of a touch screen included.
  await expect(page.getByTestId("full")).toBeVisible();
  for (const width of [360, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await expect.poll(async () => (await page.getByTestId("bar").boundingBox())?.height, `${width} px`).toBeLessThan(60);
  }
  await openInputs(page);
  const hold = page.getByTestId("hold-to-press");
  await hold.scrollIntoViewIfNeeded();
  const holdBox = await hold.boundingBox();
  if (holdBox === null) throw new Error("the button has no box");
  const hx = holdBox.x + holdBox.width / 2;
  const hy = holdBox.y + holdBox.height / 2;
  await session.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: hx, y: hy, id: 2 }] });
  await waitGlow(page, true);
  expect(await ledGlow(page)).toBeGreaterThan(0.5);
  await session.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await waitGlow(page, false);
  expect(errors, JSON.stringify(errors)).toEqual([]);
  await context.close();
});

async function viewDistance(page: Page): Promise<number> {
  return page.evaluate(() => {
    const { camera, controls } = window.orbeViewer.get();
    const position = camera.position.toArray() as number[];
    const target = controls.target.toArray() as number[];
    return Math.hypot(position[0] - target[0], position[1] - target[1], position[2] - target[2]);
  });
}

test("a plain wheel over the stage scrolls the page and Ctrl + wheel zooms", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@btn1") !== undefined, null, { timeout: 60_000 });
  await circuitLive(page);
  const canvas = page.locator("canvas");
  await canvas.scrollIntoViewIfNeeded();
  const box = await canvas.boundingBox();
  if (box === null) throw new Error("the stage has no box");
  const beforeScroll = await page.evaluate(() => window.scrollY);
  const beforeDistance = await viewDistance(page);
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  // A trusted wheel. page.mouse.wheel does not scroll this page. Reading the hint through a
  // locator would scroll it back into view and undo the wheel.
  const session = await context.newCDPSession(page);
  const ctrl = 2;
  await session.send("Input.dispatchMouseEvent", { type: "mouseWheel", x, y, deltaX: 0, deltaY: 480 });
  await page.waitForFunction((start) => window.scrollY > start + 20, beforeScroll);
  const scrolled = await page.evaluate(() => ({
    scrollY: window.scrollY,
    hint: document.querySelector("[data-testid=gesture-hint]")?.textContent ?? "",
  }));
  expect(scrolled.hint).toBe("Ctrl + scroll to zoom");
  const afterDistance = await viewDistance(page);
  expect(Math.abs(afterDistance - beforeDistance), JSON.stringify({ beforeDistance, afterDistance })).toBeLessThan(0.5);
  const zoomBox = await canvas.boundingBox();
  if (zoomBox === null) throw new Error("the stage has no box");
  const zx = zoomBox.x + zoomBox.width / 2;
  const zy = zoomBox.y + zoomBox.height / 2;
  await session.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: zx, y: zy, deltaX: 0, deltaY: -240, modifiers: ctrl });
  await session.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: zx, y: zy, deltaX: 0, deltaY: -240, modifiers: ctrl });
  await expect.poll(async () => Math.abs((await viewDistance(page)) - afterDistance)).toBeGreaterThan(afterDistance * 0.05);
  await context.close();
});

test("two fingers whose first lands on the knob's glass move the view, and tap nothing", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  // Every command the page sends its Worker.
  await context.addInitScript(() => {
    const sent: string[] = [];
    Object.assign(window, { orbeSent: sent });
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (this: Worker, message: unknown, ...rest: never[]) {
      if (typeof message === "string") sent.push(message);
      return post.call(this, message, ...rest);
    };
  });
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/knob-dial/`);
  await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@knob")?.getObjectByName("ring") !== undefined, null, { timeout: 60_000 });
  await circuitLive(page);
  const spot = await page.evaluate(() => {
    document.querySelector("canvas")?.scrollIntoView({ block: "center" });
    const { scene, camera, size } = window.orbeViewer.get();
    const at = scene.getObjectByName("@knob.lcd").getObjectByName("glass").getWorldPosition(camera.position.clone()).project(camera);
    const rect = document.querySelector("canvas").getBoundingClientRect();
    return { x: rect.left + ((at.x + 1) / 2) * size.width, y: rect.top + ((1 - at.y) / 2) * size.height };
  });
  const hit = await page.evaluate(({ x, y }) => {
    const { scene, camera, raycaster, size } = window.orbeViewer.get();
    const rect = document.querySelector("canvas").getBoundingClientRect();
    raycaster.setFromCamera({ x: ((x - rect.left) / size.width) * 2 - 1, y: -((y - rect.top) / size.height) * 2 + 1 }, camera);
    let hit = raycaster.intersectObject(scene, true)[0]?.object;
    while (hit !== undefined && hit !== null && hit.name !== "glass") hit = hit.parent;
    return hit?.name ?? "";
  }, spot);
  const scrollY = await page.evaluate(() => window.scrollY);
  const before = await page.evaluate(() => window.orbeViewer.get().camera.position.toArray() as number[]);
  const from = await page.evaluate(() => (window as unknown as { orbeSent: string[] }).orbeSent.length);
  const session = await context.newCDPSession(page);
  const finger = (id: number, x: number, y: number) => ({ x, y, id });
  await session.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [finger(1, spot.x, spot.y), finger(2, spot.x + 60, spot.y + 20)] });
  for (let step = 1; step <= 10; step += 1) {
    await session.send("Input.dispatchTouchEvent", {
      type: "touchMove",
      touchPoints: [finger(1, spot.x - step * 8, spot.y - step * 3), finger(2, spot.x + 60 + step * 8, spot.y + 20 + step * 3)],
    });
    await page.waitForTimeout(16);
  }
  await session.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  const camera = async () => {
    const after = await page.evaluate(() => window.orbeViewer.get().camera.position.toArray() as number[]);
    return Math.max(...before.map((value, k) => Math.abs(value - (after[k] ?? value))));
  };
  await expect.poll(camera).toBeGreaterThan(1);
  // Long enough for a late tap to reach the Worker, or a late scroll, which the test expects none of.
  await page.waitForTimeout(400);
  const moved = await camera();
  const toKnob = await page.evaluate(
    (from) => (window as unknown as { orbeSent: string[] }).orbeSent.slice(from).filter((text) => /"cmd":"(press|release|set)"/.test(text)),
    from,
  );
  expect({ hit, moved: moved > 1, toKnob, scrolled: (await page.evaluate(() => window.scrollY)) !== scrollY }).toEqual({ hit: "glass", moved: true, toKnob: [], scrolled: false });
  await context.close();
});

/** Where the view's camera stands and what it looks at. */
async function viewPose(page: Page | Frame): Promise<{ position: number[]; target: number[] }> {
  return page.evaluate(() => {
    const { camera, controls } = window.orbeViewer.get();
    return { position: camera.position.toArray() as number[], target: controls.target.toArray() as number[] };
  });
}
/** How much of the build the camera sees from top to bottom, in mm. Its lens grows longer as it
 * comes over the build, and it stands further away for the same picture. */
const seenHigh = (page: Page) =>
  page.evaluate(() => {
    const { camera, controls } = window.orbeViewer.get();
    return 2 * camera.position.distanceTo(controls.target) * Math.tan((camera.fov * Math.PI) / 360);
  });
const apart = (a: number[], b: number[]) => Math.hypot(...a.map((value, k) => value - (b[k] ?? 0)));

/** Waits until the canvas has its box's size and the view rests, and gives its pose. */
async function restingPose(page: Page) {
  await page.waitForFunction(() => {
    const { size } = window.orbeViewer.get();
    const box = document.querySelector("[data-testid=viewer]")!.getBoundingClientRect();
    return Math.abs(size.width - box.width) < 1 && Math.abs(size.height - box.height) < 1;
  });
  // A drag eases out by a step in each of some 60 frames, however slow, so frames tell rest and time does not.
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        let last = "";
        let still = 0;
        const look = () => {
          const { camera, controls } = window.orbeViewer.get();
          const now = JSON.stringify([camera.position.toArray(), controls.target.toArray()]);
          still = now === last ? still + 1 : 0;
          last = now;
          if (still >= 3) resolve();
          else requestAnimationFrame(look);
        };
        requestAnimationFrame(look);
      }),
  );
  return viewPose(page);
}

/** Moves each finger from its first point to its second, in ten steps. */
async function swipe(session: CDPSession, fingers: readonly (readonly [readonly [number, number], readonly [number, number]])[]) {
  const points = (share: number) => fingers.map(([from, to], id) => ({ id, x: from[0] + (to[0] - from[0]) * share, y: from[1] + (to[1] - from[1]) * share }));
  await session.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: points(0) });
  for (let step = 1; step <= 10; step += 1) await session.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: points(step / 10) });
  await session.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
}

test("a phone opens the circuit full screen, where one finger turns it and two pan and zoom, and back leaves it as it was", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  const errors = collectLogs(page, "errors");
  await instrument(page);
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await circuitLive(page);
  await waitState(page, "playing");
  const session = await context.newCDPSession(page);
  const viewer = page.getByTestId("viewer");
  const full = page.getByTestId("full");
  await page.evaluate(() => {
    const canvas = document.querySelector("canvas")!;
    canvas.scrollIntoView({ block: "center" });
    canvas.dataset.first = "";
    // A hint shows for 1.6 s, which a check after a swipe can miss.
    const seen = Object.assign(window, { hints: [] as string[] });
    new MutationObserver(() => {
      const text = document.querySelector("[data-testid=gesture-hint]")?.textContent;
      if (text) seen.hints.push(text);
    }).observe(document.body, { childList: true, subtree: true });
  });
  const at = await page.evaluate(() => ({ scroll: window.scrollY, entries: history.length }));
  const box = await viewer.boundingBox();
  const start = await restingPose(page);
  const seconds = async () => Number((await page.getByTestId("time").textContent())?.match(/[\d.]+/)?.[0]);
  const before = await seconds();
  const fills = async (width: number, height: number) => expect.poll(() => viewer.boundingBox()).toEqual({ x: 0, y: 0, width, height });

  // In and out by the button leaves the view where it was.
  await full.tap();
  await fills(390, 844);
  await expect(full).toHaveAccessibleName("Leave full screen");
  await expect(page.locator("header").first()).toHaveJSProperty("inert", true);
  await full.tap();
  await expect.poll(() => viewer.boundingBox()).toEqual(box);
  const back = await restingPose(page);
  expect(apart(back.position, start.position)).toBeLessThan(1e-3);

  await full.tap();
  await fills(390, 844);
  const opened = await restingPose(page);
  const high = await seenHigh(page);
  await swipe(session, [[[60, 130], [160, 170]]]);
  await expect.poll(async () => apart((await viewPose(page)).position, opened.position)).toBeGreaterThan(5);
  const turned = await restingPose(page);
  expect(apart(turned.target, opened.target)).toBeLessThan(1e-3);
  expect(await seenHigh(page)).toBeCloseTo(high, 1);
  await swipe(session, [[[60, 130], [130, 190]], [[160, 130], [230, 190]]]);
  await expect.poll(async () => apart((await viewPose(page)).target, turned.target)).toBeGreaterThan(5);
  const panned = await restingPose(page);
  await swipe(session, [[[150, 160], [60, 160]], [[230, 160], [320, 160]]]);
  await expect.poll(async () => apart(...(Object.values(await viewPose(page)) as [number[], number[]]))).toBeLessThan(apart(panned.position, panned.target) * 0.8);
  const moved = await restingPose(page);

  // Sideways and back up, the view is the same, and the page behind has not moved.
  await page.setViewportSize({ width: 844, height: 390 });
  await fills(844, 390);
  await expect(full).toBeInViewport({ ratio: 1 });
  await page.setViewportSize({ width: 390, height: 844 });
  await fills(390, 844);
  const upright = await restingPose(page);
  expect(apart(upright.position, moved.position)).toBeLessThan(1e-3);
  expect(await page.evaluate(() => (window as unknown as { hints: string[] }).hints)).toEqual([]);

  await page.goBack();
  await expect.poll(() => viewer.boundingBox()).toEqual(box);
  expect(page.url()).toBe(`${host.base}/orbe/blocks/nano-button-led/`);
  expect(await page.evaluate(() => ({ scroll: window.scrollY, entries: history.length }))).toEqual({ scroll: at.scroll, entries: at.entries + 1 });
  const left = await restingPose(page);
  // It looks from the same side at the same spot.
  expect(apart(left.target, moved.target)).toBeLessThan(1e-3);
  const side = ({ position, target }: { position: number[]; target: number[] }) => position.map((value, k) => (value - target[k]!) / apart(position, target));
  expect(apart(side(left), side(moved))).toBeLessThan(1e-3);
  // The same canvas and the same run.
  expect(await page.evaluate(() => ({ canvas: document.querySelector("canvas")!.dataset.first, workers: window.orbeTrack.workers.length }))).toEqual({ canvas: "", workers: 1 });
  expect(await seconds()).toBeGreaterThan(before);

  // One finger is the page's again.
  // A swipe the browser gets while it still draws can end early, so a person's second try counts.
  const [x, y] = [box!.x + 30, box!.y + 220];
  await expect(async () => {
    await swipe(session, [[[x, y], [x, y - 160]]]);
    await expect.poll(() => page.evaluate(() => window.scrollY), { timeout: 2000 }).toBeGreaterThan(at.scroll + 80);
  }).toPass({ timeout: 20_000 });
  expect(apart((await viewPose(page)).position, left.position)).toBeLessThan(1e-3);

  await full.tap();
  await fills(390, 844);
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await viewer.boundingBox())?.width).toBe(box!.width);
  await expect(page.locator("header").first()).toHaveJSProperty("inert", false);
  expect(errors, JSON.stringify(errors)).toEqual([]);
  await context.close();
});

test("a computer's Block page has no full screen button", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: VIEW });
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await circuitLive(page);
  await expect(page.getByTestId("more")).toBeVisible();
  await expect(page.getByTestId("full")).toHaveCount(0);
  await context.close();
});

test("a Block in a frame goes full screen where the frame may, and else links to its page", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  const src = `${host.base}/orbe/blocks/nano-button-led/embed/`;
  const frame = page.frameLocator("iframe");
  for (const allow of ["", 'allow="fullscreen"']) {
    // Another origin, on a page this server really serves, or Chromium refuses the frame a local address.
    await page.goto(`${host.base.replace("127.0.0.1", "localhost")}/orbe/llms.txt`);
    await page.evaluate((html) => {
      document.body.innerHTML = html;
    }, `<iframe ${allow} src="${src}" style="border:0;width:100%;height:420px"></iframe>`);
    await frame.getByRole("button", { name: "Play the circuit" }).tap();
    const full = frame.getByTestId("full");
    await expect(full).toBeVisible({ timeout: 60_000 });
    if (allow === "") {
      await expect(full).toHaveAttribute("href", "/orbe/blocks/nano-button-led/");
      await expect(full).toHaveAttribute("target", "_blank");
      continue;
    }
    await full.tap();
    await expect(full).toHaveAccessibleName("Leave full screen");
    await expect.poll(() => page.evaluate(() => document.fullscreenElement?.tagName)).toBe("IFRAME");
    await full.tap();
    await expect(full).toHaveAccessibleName("Full screen");
    await expect.poll(() => page.evaluate(() => document.fullscreenElement)).toBeNull();
  }
  await context.close();
});

test("the theme button follows a change from another tab, and the next click switches", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/`);
  const toggle = (page: Page) => page.getByRole("button", { name: "Switch between light and dark" });
  const ground = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  const [light, dark] = ["rgb(244, 244, 241)", "rgb(17, 18, 22)"];
  // With no choice of its own the page follows the system, which is light here.
  await expect.poll(ground).toBe(light);
  const other = await context.newPage();
  await other.goto(`${host.base}/orbe/parts/`);
  await toggle(other).click();
  await expect.poll(ground).toBe(dark);
  await toggle(page).click();
  await expect(page.locator("html")).toHaveClass(/\blight\b/);
  await expect(page.locator("html")).not.toHaveClass(/\bdark\b/);
  await expect.poll(ground).toBe(light);
  await context.close();
});

test("a button in the list shows an outline on keyboard focus", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await circuitLive(page);
  await openInputs(page);
  const hold = page.getByTestId("hold-to-press");
  await hold.evaluate((element) => (element as HTMLElement).focus({ focusVisible: true }));
  const outline = await hold.evaluate((element) => {
    const style = getComputedStyle(element);
    return { style: style.outlineStyle, width: style.outlineWidth, color: style.outlineColor };
  });
  // The page is light, so the view and its outline are too.
  expect(outline).toEqual({ style: "solid", width: "3px", color: "rgb(27, 28, 32)" });
  await context.close();
});

test("sitemap.xml lists hubs, Blocks and listed parts with lastmod and omits unlisted parts and embed routes", async ({ browser, host }) => {
  const index = JSON.parse(readFileSync(join(registryDir(), "index.json"), "utf8")) as {
    items: { name: string; version: string; type: string; listed?: boolean }[];
  };
  const newest = newestPerName(index.items);
  const blockIds = newest.filter((row) => row.type === "block").map((row) => row.name);
  const listedPartIds = newest.filter((row) => row.type === "part" && row.listed !== false).map((row) => row.name);
  const unlistedPartIds = newest.filter((row) => row.type === "part" && row.listed === false).map((row) => row.name);
  expect(blockIds.length).toBeGreaterThan(0);
  expect(listedPartIds.length).toBeGreaterThan(0);
  expect(unlistedPartIds.length).toBeGreaterThan(0);
  const context = await browser.newContext();
  const page = await context.newPage();
  const response = await page.goto(`${host.base}/orbe/sitemap.xml`);
  expect(response?.ok(), String(response?.status())).toBe(true);
  expect(response?.headers()["content-type"] ?? "").toMatch(/xml/);
  const xml = (await response?.text()) ?? "";
  const locs = [...xml.matchAll(/<loc>([^<]*)<\/loc>/g)].map((match) => match[1]);
  const lastmods = [...xml.matchAll(/<lastmod>([^<]*)<\/lastmod>/g)].map((match) => match[1]);
  expect(locs).toContain("https://orbefab.com/orbe/");
  expect(locs).toContain("https://orbefab.com/orbe/blocks/");
  expect(locs).toContain("https://orbefab.com/orbe/parts/");
  for (const id of blockIds) expect(locs, id).toContain(`https://orbefab.com/orbe/blocks/${id}/`);
  for (const id of listedPartIds) expect(locs, id).toContain(`https://orbefab.com/orbe/parts/${id}/`);
  for (const id of unlistedPartIds) expect(locs, id).not.toContain(`https://orbefab.com/orbe/parts/${id}/`);
  expect(xml).not.toContain("/embed/");
  expect(locs).toHaveLength(3 + blockIds.length + listedPartIds.length);
  expect(lastmods).toHaveLength(locs.length);
  for (const date of lastmods) expect(date).toMatch(/^\d{4}-\d{2}-\d{2}$/);
  await context.close();
});

test("pages emit valid JSON-LD and listed parts stay indexable", async ({ host }) => {
  const readLd = async (path: string) => {
    const html = await (await fetch(`${host.base}${path}`)).text();
    const match = html.match(/<script[^>]*type="application\/ld\+json"[^>]*>([\s\S]*?)<\/script>/);
    expect(match, path).not.toBeNull();
    return { html, ld: JSON.parse(match![1]!) as Record<string, unknown> };
  };

  const home = await readLd("/orbe/");
  expect(home.ld["@type"]).toBe("SoftwareApplication");
  expect(home.ld.name).toBe("orbe");
  expect(home.ld.applicationCategory).toBe("DeveloperApplication");

  const part = await readLd("/orbe/parts/led-5mm/");
  expect(part.html).not.toContain('name="robots" content="noindex"');
  expect(part.ld["@type"]).toBe("BreadcrumbList");

  const block = await readLd("/orbe/blocks/nano-button-led/");
  expect(block.ld["@type"]).toBe("BreadcrumbList");
});

/** Runs in the page before its scripts, and takes WebGL 2 away. */
function noWebgl2(): void {
  const real = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, kind: string, ...rest: unknown[]) {
    if (kind === "webgl2") return null;
    return (real as (...args: unknown[]) => unknown).call(this, kind, ...rest);
  } as typeof real;
}

test("with no WebGL 2 a part page says so and does not say which value it shows", async ({ browser, host }) => {
  const context = await browser.newContext();
  await context.addInitScript(noWebgl2);
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/parts/resistor-axial/`);
  await expect(page.getByTestId("no-webgl")).toHaveText("Your browser can't show 3D here.");
  await expect(page.getByTestId("shown-at")).toHaveCount(0);
  await context.close();
});

test("an unknown path answers 404 with the site's page and logs no page error", async ({ browser, host }) => {
  for (const path of ["/orbe/no-such-page", "/orbe/parts/no-such-part/"]) {
    const context = await browser.newContext();
    const page = await context.newPage();
    const pageErrors: string[] = [];
    page.on("pageerror", (error) => pageErrors.push(error.message));
    const response = await page.goto(`${host.base}${path}`);
    await page.waitForTimeout(1000);
    const main = page.locator("main");
    expect(response?.status(), path).toBe(404);
    await expect(page.locator("h1")).toHaveText("Page not found");
    expect(await page.title(), path).toBe("Page not found | Orbefab");
    for (const { label, href } of MENU) await expect(main.getByRole("link", { name: label })).toHaveAttribute("href", href);
    expect(pageErrors, path).toEqual([]);
    await context.close();
  }
});

test("the theme choice persists across a reload and between pages", async ({ browser, host }) => {
  const context = await browser.newContext();
  await context.addInitScript(() => {
    const seen = [];
    localStorage.setItem("theme", "light");
    const watch = (el) => {
      const note = () => seen.push(el.className);
      note();
      new MutationObserver(note).observe(el, { attributes: true, attributeFilter: ["class"] });
    };
    const root = document.documentElement;
    if (root) watch(root);
    else {
      new MutationObserver((_records, observer) => {
        const el = document.documentElement;
        if (!el) return;
        observer.disconnect();
        watch(el);
      }).observe(document, { childList: true });
    }
    Object.assign(window, { themeClasses: seen });
  });
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/parts/`);
  await page.waitForTimeout(300);
  const seen = await page.evaluate(() => (window as unknown as { themeClasses: string[] }).themeClasses);
  expect(seen.every((name) => !name.split(/\s+/).includes("dark")), JSON.stringify(seen)).toBe(true);
  expect(await page.evaluate(() => document.documentElement.classList.contains("light"))).toBe(true);
  await page.reload();
  expect(await page.evaluate(() => localStorage.getItem("theme"))).toBe("light");
  expect(await page.evaluate(() => document.documentElement.classList.contains("light"))).toBe(true);
  await page.goto(`${host.base}/orbe/blocks/`);
  expect(await page.evaluate(() => document.documentElement.classList.contains("light"))).toBe(true);
  expect(await page.evaluate(() => localStorage.getItem("theme"))).toBe("light");
  await context.close();
});

test("a Block's page has Inputs only when its scene has something to change, and the rest of the bar stays", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: VIEW });
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await circuitLive(page);
  await expect(page.getByTestId("bar").getByTestId("chip-inputs")).toBeVisible();
  // The button wears its mark, and with only the circuit nothing does.
  const mark = () => page.evaluate(() => window.orbeViewer?.get().scene.getObjectByName("mark:@btn1")?.visible === true);
  await expect.poll(mark).toBe(true);
  await page.keyboard.press("h");
  await expect.poll(mark).toBe(false);
  await page.keyboard.press("h");
  await expect.poll(mark).toBe(true);
  const bar = await page.getByTestId("bar").boundingBox();
  await openInputs(page);
  await expect(page.getByTestId("input")).toHaveText(["ButtonHold to press"]);
  expect(await page.getByTestId("bar").boundingBox()).toEqual(bar);
  // The page has no clock and no speed.
  for (const id of ["clock", "speed"]) await expect(page.getByTestId(id), id).toHaveCount(0);

  await page.goto(`${host.base}/orbe/blocks/nano-led-fade/`);
  await circuitLive(page);
  await expect(page.getByTestId("play")).toBeVisible();
  await expect(page.getByTestId("chip-serial")).toBeVisible();
  await expect(page.getByTestId("chip-inputs")).toHaveCount(0);
  await context.close();
});

test("More's menu is whole on a phone and in larger text, on a Block's page and on a part's", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: VIEW });
  const page = await context.newPage();
  const cdp = await context.newCDPSession(page);
  for (const [path, only] of [["blocks/nano-button-led", [false, true]], ["parts/led-5mm", [false]]] as const) {
    await page.goto(`${host.base}/orbe/${path}/`);
    if (only.length > 1) await circuitLive(page);
    for (const standard of [16, 24]) {
      await cdp.send("Page.setFontSizes", { fontSizes: { standard } });
      for (const width of [320, 390, 620]) {
        await page.setViewportSize({ width, height: 800 });
        for (const on of only) {
          await menuFits(page, `${path} at ${width} px, text ${standard}, Only the circuit ${on ? "on" : "off"}`);
          if (only.length > 1) await page.keyboard.press("h");
        }
      }
    }
  }
  await context.close();
});

test("a view starts light or dark as its page is, and every page keeps the background a person picks", async ({ browser, host }) => {
  test.setTimeout(180_000);
  const context = await browser.newContext({ viewport: VIEW, colorScheme: "light" });
  const page = await context.newPage();
  const asked = scenePictures(page);
  const back = (hex: string) =>
    page.waitForFunction((hex) => window.orbeViewer?.get().scene.background?.getHexString() === hex.slice(1), hex, { timeout: 60_000 });

  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await back(BACKS.light);
  await page.getByRole("button", { name: "Switch between light and dark" }).click();
  await expect(page.locator("html")).toHaveClass(/\bdark\b/);
  await back(BACKS.dark);
  asked.length = 0;
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/embed/`);
  await page.getByRole("button", { name: "Play the circuit" }).click();
  await back(BACKS.dark);
  // The device is light and the page dark, and only the dark picture loads.
  expect(asked).toEqual(["scene-dark.webp"]);

  await page.getByTestId("more").click();
  await page.getByTestId("background-plain").click();
  await back("#141519");
  await expect(page.locator("html")).toHaveClass(/\bdark\b/);
  await page.goto(`${host.base}/orbe/parts/resistor-axial/`);
  await back("#141519");
  // The background picked is light on a light page.
  await page.getByRole("button", { name: "Switch between light and dark" }).click();
  await back("#dfdedb");
  await context.close();
});

test("an embed is a picture until a press, then the circuit, and does not overflow at 320px", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 320, height: 640 } });
  const page = await context.newPage();
  const urls: string[] = [];
  page.on("request", (request) => urls.push(new URL(request.url()).pathname));
  const response = await page.goto(`${host.base}/orbe/blocks/nano-button-led/embed/`);
  expect(response?.ok()).toBe(true);
  const headers = response?.headers() ?? {};
  expect((headers["x-frame-options"] ?? "").toLowerCase()).not.toContain("deny");
  expect(headers["content-security-policy"] ?? "").not.toContain("frame-ancestors 'none'");
  expect(await page.locator('meta[name="robots"]').getAttribute("content")).toBe("noindex");
  await expect(page.locator("header")).toHaveCount(0);
  await expect(page.locator("footer")).toHaveCount(0);
  await expect(page.getByTestId("block-embed").getByRole("img")).toBeVisible();
  await pictureFits(page, "nano-button-led");
  await expect(page.getByTestId("embed-strip")).toHaveAttribute("href", "/orbe/blocks/nano-button-led/");
  await page.waitForLoadState("networkidle");
  expect(urls.filter((path) => /wasm|\.txt$/.test(path))).toEqual([]);
  await page.getByRole("button", { name: "Play the circuit" }).click();
  await circuitLive(page);
  await expect(page.getByTestId("chip-inputs")).toBeVisible();
  const wide = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
  expect(wide).toBe(false);
  // One file has every part of the circuit, so the registry's Worker runs for none.
  expect(urls.filter((path) => path.startsWith("/orbe/r/"))).toEqual([]);
  await context.close();
});

test("a Block's page gives the line that puts its circuit on any page", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await page.getByRole("button", { name: "Embed" }).click();
  const box = page.getByRole("dialog", { name: "Put this circuit on your page" });
  await box.getByRole("button", { name: "Copy" }).click();
  await expect(box.getByRole("button", { name: "Copied" })).toBeVisible();
  const line = await page.evaluate(() => navigator.clipboard.readText());
  expect(line).toBe(embedLine("nano-button-led", "Button and LED on a Nano"));
  await page.keyboard.press("Escape");
  await expect(box).toBeHidden();
  await context.close();
});

test("the embed of a Block that is not here is one line", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  // The page stops itself, so it never says it loaded.
  const response = await page.goto(`${host.base}/orbe/blocks/no-such-block/embed/`, { waitUntil: "commit" });
  expect(response?.status()).toBe(404);
  await expect(page.locator("body")).toHaveText("There is no circuit at this address.");
  await context.close();
});

test("every page title ends with | Orbefab", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  const pages: readonly (readonly [string, string])[] = [
    ["/orbe/", "Docs | Orbefab"],
    ["/orbe/blocks/", "Blocks | Orbefab"],
    ["/orbe/parts/", "Parts | Orbefab"],
    ["/orbe/blocks/nano-button-led/", "Button and LED on a Nano | Orbefab"],
    ["/orbe/blocks/nano-button-led/embed/", "Button and LED on a Nano | Orbefab"],
    ["/orbe/parts/resistor-axial/", ""],
    ["/orbe/no-such-page", "Page not found | Orbefab"],
  ];
  for (const [path, exact] of pages) {
    const response = await page.goto(`${host.base}${path}`);
    expect(response !== null, path).toBe(true);
    const title = await page.title();
    expect(title.endsWith(" | Orbefab"), `${path} ${title}`).toBe(true);
    if (exact !== "") expect(title, path).toBe(exact);
    if (path.endsWith("/embed/")) expect(title.startsWith("Button and LED"), title).toBe(true);
  }
  await context.close();
});

test.describe("cache", () => {
  async function head(base: string, path: string, headers: Record<string, string> = {}) {
    const response = await fetch(`${base}${path}`, { headers, redirect: "manual" });
    await response.arrayBuffer();
    return { status: response.status, cache: response.headers.get("cache-control") ?? "", etag: response.headers.get("etag") };
  }

  test("a registry file revalidates against its ETag, and an unchanged one answers 304", async ({ host }) => {
    const index = (await (await fetch(`${host.base}/orbe/r/index.json`)).json()) as {
      items: { name: string; version: string; url: string }[];
    };
    const row = newestRow(index.items, "led-5mm");
    const record = await (await fetch(new URL(row.url, `${host.base}/orbe/r/index.json`))).json();
    const file = `/orbe/r/files/${record.files[0].sha256}`;
    const hit = await head(host.base, file);
    const again = await head(host.base, file, { "If-None-Match": hit.etag ?? "" });
    expect(
      hit.status === 200 && hit.etag !== null && /max-age=31536000, immutable/.test(hit.cache) && again.status === 304,
      JSON.stringify({ hit, again }),
    ).toBe(true);
  });

  // fetch asks for encodings of its own and decodes the answer, so this reads what is sent.
  function sent(url: string, headers: Record<string, string>) {
    return new Promise<{ status: number; headers: IncomingHttpHeaders; body: Buffer }>((resolve, reject) => {
      httpGet(url, { headers }, (response) => {
        const chunks: Buffer[] = [];
        response.on("data", (chunk: Buffer) => chunks.push(chunk));
        response.on("error", reject);
        response.on("end", () => resolve({ status: response.statusCode ?? 0, headers: response.headers, body: Buffer.concat(chunks) }));
      }).on("error", reject);
    });
  }

  // wrangler dev does not encode with zstd, and it compresses an answer with no type, which
  // Cloudflare does not. So the type is checked as well as the encoding.
  test("a model comes compressed to a client that takes it, raw to one that does not, and with the same bytes", async ({ host }) => {
    const index = (await (await fetch(`${host.base}/orbe/r/index.json`)).json()) as {
      items: { name: string; version: string; url: string }[];
    };
    const row = newestRow(index.items, "led-5mm");
    const record = (await (await fetch(new URL(row.url, `${host.base}/orbe/r/index.json`))).json()) as ServedRecord;
    const sha256 = record.files.find((file) => file.path.endsWith(".glb"))?.sha256 ?? "";
    const url = `${host.base}/orbe/r/files/${sha256}`;
    const cases: [Record<string, string>, string | undefined, (body: Buffer) => Buffer][] = [
      [{ "Accept-Encoding": "gzip" }, "gzip", gunzipSync],
      [{ "Accept-Encoding": "br" }, "br", brotliDecompressSync],
      [{ "Accept-Encoding": "identity" }, undefined, (body) => body],
      [{}, undefined, (body) => body],
      [{ Range: "bytes=0-99" }, undefined, (body) => body],
    ];
    const sizes: number[] = [];
    for (const [headers, encoding, decode] of cases) {
      const got = await sent(url, headers);
      const asked = JSON.stringify(headers);
      expect(got.status, asked).toBe(200);
      expect(got.headers["content-encoding"], asked).toBe(encoding);
      expect(got.headers["content-type"], asked).toBe("text/plain");
      expect(got.headers["cache-control"], asked).toBe("public, max-age=31536000, immutable");
      expect(got.headers["access-control-allow-origin"], asked).toBe("*");
      expect(createHash("sha256").update(decode(got.body)).digest("hex"), asked).toBe(sha256);
      sizes.push(got.body.length);
    }
    const [gzip = 0, br = 0, raw = 0] = sizes;
    expect(gzip < raw && br < raw, JSON.stringify(sizes)).toBe(true);
  });

  test("a missing registry file answers 404 with no immutable cache", async ({ host }) => {
    const miss = await head(host.base, "/orbe/r/files/0000000000000000000000000000000000000000000000000000000000000000");
    expect(miss.status === 404 && !/immutable/.test(miss.cache), JSON.stringify(miss)).toBe(true);
  });

  test("a hashed build file keeps for a year", async ({ host }) => {
    const html = await (await fetch(`${host.base}/orbe/`)).text();
    const asset = html.match(/\/orbe\/assets\/[^"]+\.css/)?.[0];
    const built = await head(host.base, asset ?? "");
    expect(built.status === 200 && /max-age=31536000, immutable/.test(built.cache), JSON.stringify({ asset, built })).toBe(true);
  });

  test("a name@version.json record revalidates like the index", async ({ host }) => {
    const indexHit = await head(host.base, "/orbe/r/index.json");
    const index = await (await fetch(`${host.base}/orbe/r/index.json`)).json();
    const row = index.items.find((item: { url: string }) => item.url.includes("@"));
    const at = await head(host.base, `/orbe/r/${row.url}`);
    const again = await head(host.base, `/orbe/r/${row.url}`, { "If-None-Match": at.etag ?? "" });
    expect(
      at.status === 200 &&
        at.etag !== null &&
        !/immutable/.test(at.cache) &&
        !/max-age=31536000/.test(at.cache) &&
        at.cache === indexHit.cache &&
        again.status === 304,
      JSON.stringify({ at, again, indexHit }),
    ).toBe(true);
  });

  test("a path that only starts with /orbe is not this site's", async ({ host }) => {
    const outside = await head(host.base, "/orbefoo");
    expect(outside.status, JSON.stringify(outside)).toBe(404);
  });
});

test("an old /embedded URL redirects to the same path under /orbe, and the query stays", async ({ host }) => {
  const cases = [
    ["/embedded", "/orbe"],
    ["/embedded/", "/orbe/"],
    ["/embedded/r/led-5mm.json", "/orbe/r/led-5mm.json"],
    ["/embedded/install.sh", "/orbe/install.sh"],
    ["/embedded/parts/?q=led", "/orbe/parts/?q=led"],
  ];
  for (const [from, to] of cases) {
    const response = await fetch(`${host.base}${from}`, { redirect: "manual" });
    await response.arrayBuffer();
    const location = response.headers.get("location") ?? "";
    const got = new URL(location, host.base);
    expect(response.status, `${from} -> ${location}`).toBe(301);
    expect(`${got.pathname}${got.search}`, `${from} -> ${location}`).toBe(to);
  }
  const outside = await fetch(`${host.base}/embeddedfoo`, { redirect: "manual" });
  await outside.arrayBuffer();
  expect(outside.status, "embeddedfoo").toBe(404);
  const direct = await fetch(`${host.base}/orbe/r/index.json`);
  const followed = await fetch(`${host.base}/embedded/r/index.json`);
  expect(followed.status).toBe(200);
  expect(await followed.text()).toBe(await direct.text());
});

test.describe("registry count", () => {
  type Point = { indexes: string[]; blobs: string[]; doubles: number[] };

  // wrangler dev discards Analytics Engine writes, so this runs the Worker's own module with a
  // dataset that keeps them, and its assets are the registry the server under test serves.
  async function counted(base: string, path: string, headers: Record<string, string>) {
    const points: Point[] = [];
    const env = {
      ASSETS: { fetch: (request: Request) => fetch(request, { redirect: "manual" }) },
      REGISTRY_COUNT: { writeDataPoint: (point: Point) => void points.push(point) },
    };
    const response: Response = await worker.fetch(new Request(`${base}${path}`, { headers }), env);
    await response.arrayBuffer();
    return { status: response.status, points };
  }

  test("the deploy config binds the dataset the Worker writes to", () => {
    const config = JSON.parse(readFileSync(join(REPO, "apps/site/dist/orbefab_embedded/wrangler.json"), "utf8")) as {
      analytics_engine_datasets?: { binding: string; dataset?: string }[];
    };
    expect(config.analytics_engine_datasets).toEqual([{ binding: "REGISTRY_COUNT", dataset: "orbe_registry_requests" }]);
  });

  test("orbe's request for the index writes one data point with its kind, version and facts, and no IP", async ({ host }) => {
    const ip = "203.0.113.7";
    const got = await counted(host.base, "/orbe/r/index.json", {
      "User-Agent": "orbe/0.12.0",
      "X-Orbe-Env": "os=linux arch=x86_64 cmd=add ci=0 agent=claude",
      "X-Orbe-Count": "1",
      "CF-Connecting-IP": ip,
      "X-Forwarded-For": ip,
    });
    expect(got.status).toBe(200);
    expect(got.points).toEqual([
      { indexes: ["index"], blobs: ["index", "", "orbe/0.12.0", "linux", "x86_64", "add", "0", "claude"], doubles: [200, 1] },
    ]);
    expect(JSON.stringify(got.points)).not.toContain(ip);
  });
});
