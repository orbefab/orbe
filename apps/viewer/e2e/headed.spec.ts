import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { BrowserContext, Page } from "@playwright/test";
import {
  canvasColours,
  collectLogs,
  expect,
  headedSession,
  ledGlow,
  orbeJson,
  pointOn,
  REPO,
  shot,
  skyPoints,
  stageTheme,
  test,
  textOf,
  waitState,
  type OrbeEnvelope,
} from "../../../e2e/support";

/** led-5mm's `readings.brightness.full`, the current the viewer draws at glow 1. */
const LED_FULL_A = 0.01;
const VIEW = { width: 1280, height: 720 };
const SCENE = "blocks/nano-button-led/scene.jsonc";
/** Where the test writes the same scene with a second breadboard 100 mm beside it, which widens
 * its bounds. */
const WIDER = ".scratch/headed-wider";
/** Where the test writes the same scene with a green LED, whose model the page has not loaded. */
const GREEN = ".scratch/headed-green";
/** Where the test writes blocks/nano-neopixel-ring's scene with a plain LED lit beside the ring. */
const RING = ".scratch/headed-ring";

interface Camera {
  readonly position: number[];
  readonly target: number[];
}

function cameraOf(page: Page): Promise<Camera> {
  return page.evaluate(() => {
    const { camera, controls } = window.orbeViewer.get();
    return { position: camera.position.toArray(), target: controls.target.toArray() };
  });
}

/** Damping on or off. Off, the camera stops where a drag leaves it. */
function damping(page: Page, on: boolean): Promise<void> {
  return page.evaluate((on) => {
    window.orbeViewer.get().controls.enableDamping = on;
  }, on);
}

/** The largest difference between two cameras' coordinates, in mm. */
function moved(a: Camera, b: Camera): number {
  const all = [...a.position, ...a.target].map((value, index) => Math.abs(value - ([...b.position, ...b.target][index] ?? 0)));
  return Math.max(...all);
}

/** Writes `scene`, a copy of `block`'s scene, to `dir` with the Block's files it needs. */
function blockCopy(block: string, dir: string, files: readonly string[], scene: string): void {
  rmSync(join(REPO, dir), { recursive: true, force: true });
  mkdirSync(join(REPO, dir, "build"), { recursive: true });
  // A block.jsonc reads the parts beside `blocks/`, two folders up, the repo's own.
  for (const file of ["block.jsonc", ...files]) copyFileSync(join(REPO, block, file), join(REPO, dir, file));
  writeFileSync(join(REPO, dir, "scene.jsonc"), scene);
}

/** The id of the scene the page draws, which a new scene message replaces. */
function drawn(page: Page): Promise<string> {
  return page.evaluate(() => window.orbeViewer.get().scene.getObjectByName("@btn1")?.uuid ?? "");
}

test.describe("live session", () => {
  let context: BrowserContext;
  let page: Page;
  let logs: string[] = [];
  let env: NodeJS.ProcessEnv = process.env;
  let session = { ok: false, url: null as string | null, error: null as unknown, runtime: "" };

  const orbe = (...args: string[]): OrbeEnvelope => orbeJson(process.env.ORBE ?? "", args, env);

  test.beforeAll(async ({ browser }) => {
    session = headedSession();
    env = { ...process.env, XDG_RUNTIME_DIR: session.runtime };
    delete env.ORBE_SESSION;
    delete env.ORBE_VIEWER_DIR;
    context = await browser.newContext({ viewport: VIEW });
    page = await context.newPage();
    logs = collectLogs(page, "all");
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("`orbe open --headed --no-browser` opens the scene and gives the page's URL", () => {
    const url = session.url ?? "";
    expect(session.ok && /^http:\/\/127\.0\.0\.1:\d+\/#t=[0-9a-f]{64}$/.test(url), JSON.stringify({
      ok: session.ok,
      error: session.error,
      url: url.replace(/#t=.*/, "#t=<token>"),
    })).toBe(true);
  });

  test("the page draws the session's scene, paused at t = 0", async () => {
    await page.goto(session.url ?? "");
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@btn1") !== undefined, null, { timeout: 30_000 });
    await waitState(page, "paused");
    await page.waitForTimeout(800);
    expect(await textOf(page, "time")).toBe("t = 0.000000 s");
    expect(await page.locator('[data-testid="world"]').count()).toBe(0);
    await shot(page, "headed-opened");
  });

  test("window.orbeFixture is absent", async () => {
    expect(await page.evaluate(() => !("orbeFixture" in window))).toBe(true);
  });

  test("play runs the session: `orbe get` sees it playing past t = 0", async () => {
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
    await page.waitForTimeout(500);
    const before = orbe("get", "@led1");
    expect({ state: before.state, past: (before.t_ps ?? 0) > 0 }).toEqual({ state: "playing", past: true });
    await shot(page, "headed-playing");
  });

  test("held and paused, `orbe get @led1` reads lit at the current the viewer glows at", async () => {
    const stem = await pointOn(page, "@btn1", "stem");
    await page.mouse.move(stem.x, stem.y);
    await page.mouse.down();
    await page.waitForFunction(
      () => window.orbeViewer.get().scene.getObjectByName("@led1").getObjectByName("body").material.emissiveIntensity > 0.5,
      null,
      { timeout: 10_000 },
    );
    await page.waitForTimeout(300);
    await shot(page, "headed-pressed-lit");
    const paused = orbe("pause");
    await waitState(page, "paused");
    await page.waitForTimeout(200);
    const lit = orbe("get", "@led1");
    const drawn = await ledGlow(page);
    const read = (lit.data?.value?.i ?? 0) / LED_FULL_A;
    expect({
      paused: paused.ok,
      state: lit.data?.value?.state,
      close: Math.abs(drawn - read) <= 0.05 * read,
    }).toEqual({ paused: true, state: "lit", close: true });
    await shot(page, "headed-paused-lit");
  });

  test("released and playing, @led1 goes dark and `orbe get` reads it off", async () => {
    await page.mouse.up();
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
    await page.waitForFunction(
      () => window.orbeViewer.get().scene.getObjectByName("@led1").getObjectByName("body").material.emissiveIntensity < 0.05,
      null,
      { timeout: 10_000 },
    );
    const off = orbe("get", "@led1");
    expect(off.data?.value?.state).toBe("off");
    await shot(page, "headed-released");
  });

  test("`orbe open` of the same scene keeps the camera where the person left it", async () => {
    await damping(page, false);
    const framed = await cameraOf(page);
    // A drag on the floor, clear of every part, orbits.
    await page.mouse.move(150, 600);
    await page.mouse.down();
    await page.mouse.move(250, 560, { steps: 8 });
    await page.mouse.up();
    await page.waitForTimeout(300);
    const orbited = await cameraOf(page);
    expect(moved(orbited, framed), JSON.stringify({ framed, orbited })).toBeGreaterThan(5);
    const before = await drawn(page);
    expect(orbe("open", SCENE).ok).toBe(true);
    await expect.poll(() => drawn(page), { timeout: 30_000 }).not.toBe(before);
    await page.waitForTimeout(500);
    const after = await cameraOf(page);
    expect(moved(after, orbited), JSON.stringify({ orbited, after })).toBeLessThan(1e-6);
    await shot(page, "headed-reopened");
  });

  test("`orbe open` of the same scene with a model the page has not loaded keeps the camera too", async () => {
    await damping(page, false);
    await page.mouse.move(150, 600);
    await page.mouse.down();
    await page.mouse.move(110, 620, { steps: 8 });
    await page.mouse.up();
    await page.waitForTimeout(300);
    const orbited = await cameraOf(page);
    const text = readFileSync(join(REPO, SCENE), "utf8").replace('"led1": { "type": "led-5mm" }', '"led1": { "type": "led-5mm-green" }');
    expect(text).toContain("led-5mm-green");
    blockCopy("blocks/nano-button-led", GREEN, ["build/button.ino.hex"], text);
    const before = await drawn(page);
    try {
      const name = (orbe("get", "@led1") as OrbeEnvelope & { session?: string }).session ?? "";
      const opened = orbe("open", `${GREEN}/scene.jsonc`, "--session", name);
      expect(opened.ok, JSON.stringify(opened.error)).toBe(true);
      // The page loads the new model, and only then draws the new scene.
      await expect.poll(() => drawn(page), { timeout: 30_000 }).not.toBe(before);
      await page.waitForTimeout(500);
      const after = await cameraOf(page);
      expect(moved(after, orbited), JSON.stringify({ orbited, after })).toBeLessThan(1e-6);
      await shot(page, "headed-reopened-green");
    } finally {
      rmSync(join(REPO, GREEN), { recursive: true, force: true });
      await damping(page, true);
    }
  });

  test("`orbe open` of a scene whose bounds grew frames the camera on it", async () => {
    const orbited = await cameraOf(page);
    const text = readFileSync(join(REPO, SCENE), "utf8")
      .replace('"bb": { "type": "breadboard-400" },', '"bb": { "type": "breadboard-400" }, "bb2": { "type": "breadboard-400" },')
      .replace('"bb": { "at": [0, 0, 0] },', '"bb": { "at": [0, 0, 0] }, "bb2": { "at": [0, 100, 0] },');
    expect(text).toContain('"bb2": { "at"');
    blockCopy("blocks/nano-button-led", WIDER, ["build/button.ino.hex"], text);
    try {
      // The session the page watches, which a scene in another folder names only by `--session`.
      const name = (orbe("get", "@led1") as OrbeEnvelope & { session?: string }).session ?? "";
      const opened = orbe("open", `${WIDER}/scene.jsonc`, "--session", name);
      expect(opened.ok, JSON.stringify(opened.error)).toBe(true);
      await page.waitForFunction(() => window.orbeViewer.get().scene.getObjectByName("@bb2") !== undefined, null, { timeout: 30_000 });
      await page.waitForTimeout(500);
      const after = await cameraOf(page);
      expect(moved(after, orbited), JSON.stringify({ orbited, after })).toBeGreaterThan(5);
      await shot(page, "headed-reopened-wider");
    } finally {
      rmSync(join(REPO, WIDER), { recursive: true, force: true });
      await damping(page, true);
    }
  });

  test("a lit addressable LED's halo only adds to a lit plain LED beside it", async () => {
    const text = readFileSync(join(REPO, "blocks/nano-neopixel-ring/scene.jsonc"), "utf8")
      .replace('"ring": { "type": "neopixel-ring-16" },', '"ring": { "type": "neopixel-ring-16" }, "r9": { "type": "resistor-axial", "resistance": "220" }, "led9": { "type": "led-5mm" },')
      .replace('"ring": { "at": [92, 0, 0] },', '"ring": { "at": [92, 0, 0] }, "r9": { "at": [75, 22, 0] }, "led9": { "at": [92, 22, 0] },')
      .replace('["bb.g29", "ring.DIN", { "color": "#2563eb" }],', '["bb.g29", "ring.DIN", { "color": "#2563eb" }], ["bb.Y23", "r9.a"], ["r9.b", "led9.anode"], ["led9.cathode", "bb.Z23"],');
    expect(text.match(/r9|led9/g)?.length).toBe(8);
    blockCopy("blocks/nano-neopixel-ring", RING, ["build/ring.ino.hex"], text);
    const name = (orbe("get", "@bb") as OrbeEnvelope & { session?: string }).session ?? "";
    const opened = orbe("open", `${RING}/scene.jsonc`, "--session", name);
    expect(opened.ok, JSON.stringify(opened.error)).toBe(true);
    await page.waitForFunction(() => window.orbeViewer.get().scene.getObjectByName("@led9")?.getObjectByName("body") !== undefined, null, {
      timeout: 30_000,
    });
    // The LED is lit from t = 0, and the ring is dark until the sketch's first colours latch.
    await page.waitForFunction(() => window.orbeViewer.get().scene.getObjectByName("@led9").getObjectByName("body").material.emissiveIntensity > 0.5);
    await page.waitForTimeout(500);
    const ringLit = () =>
      page.evaluate(() => {
        let lit = false;
        window.orbeViewer
          .get()
          .scene.getObjectByName("@ring")
          ?.traverse((mesh) => {
            if (mesh.material?.emissiveIntensity > 0 && mesh.material.emissive.getHex() !== 0) lit = true;
          });
        return lit;
      });
    expect(await ringLit()).toBe(false);
    const led = await pointOn(page, "@led9", "body");
    const [alone] = await canvasColours(page, [led]);
    expect(orbe("step", "400ms").ok).toBe(true);
    await expect.poll(ringLit).toBe(true);
    await page.waitForTimeout(500);
    const [beside] = await canvasColours(page, [led]);
    await shot(page, "headed-ring-beside-led");
    expect(
      beside?.every((channel, k) => channel >= (alone?.[k] ?? 0) - 2),
      JSON.stringify({ alone, beside }),
    ).toBe(true);
  });

  test("in the light theme, the ring's bloom leaves the background as the stage colour", async () => {
    await stageTheme(page, "light");
    try {
      await page.waitForTimeout(500);
      const sky = await skyPoints(page);
      expect(sky.length).toBeGreaterThan(0);
      const colours = await canvasColours(page, sky);
      const off = colours.filter((colour) => Math.max(...colour.map((channel, k) => Math.abs(channel - ([233, 233, 236][k] as number)))) > 2);
      await shot(page, "headed-ring-light");
      expect(off, JSON.stringify(off.slice(0, 5))).toEqual([]);
    } finally {
      await stageTheme(page, "dark");
      rmSync(join(REPO, RING), { recursive: true, force: true });
    }
  });

  test("the session refused no command the page sent", async () => {
    expect(await textOf(page, "errors")).toBeNull();
  });

  test("the page logged no error", () => {
    expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
  });

  test("`orbe close` ends the page's session and the page says why", async () => {
    const closed = orbe("close");
    await page.waitForSelector('[data-testid="closed"]', { timeout: 10_000 });
    expect({ ok: closed.ok, why: await textOf(page, "closed") }).toEqual({
      ok: true,
      why: "the session ended: `orbe close` ended the session",
    });
    await shot(page, "headed-closed");
  });
});
