import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Browser, BrowserContext, Page } from "@playwright/test";
import {
  cameraOf,
  canvasColours,
  collectLogs,
  expect,
  headedSession,
  ledGlow,
  moved,
  orbeJson,
  pointOn,
  REPO,
  renderAgainstPage,
  shot,
  skyPoints,
  stageTheme,
  startCards,
  test,
  textOf,
  twoFrames,
  viewSettled,
  waitState,
  type OrbeEnvelope,
} from "../../../e2e/support";
import { project } from "../../../e2e/project.mjs";

/** led-5mm's `readings.brightness.full`, the current the viewer draws at glow 1. */
const LED_FULL_A = 0.01;
const VIEW = { width: 1280, height: 720 };
const SCENE = "blocks/nano-button-led/scene.jsonc";
/** Where the test writes the same scene with a second breadboard 100 mm beside it, which widens
 * its bounds. */
const WIDER = ".scratch/headed-wider";
/** Where the test writes the same scene with a green LED, whose model the page has not loaded. */
const GREEN = ".scratch/headed-green";
/** The most a cell of `orbe render`'s picture may differ from the page's, in levels of its
 * average colour. */
const WORST_CELL = 80;
/** Where the test writes blocks/nano-neopixel-ring's scene with a plain LED lit beside the ring. */
const RING = ".scratch/headed-ring";
/** The first target with its LED on 5 V through too little resistance. */
const BURNING = ".scratch/headed-burning";
/** The first target as a project whose tests the page follows. */
const TESTED = ".scratch/headed-tested";

/** Damping on or off. Off, the camera stops where a drag leaves it. */
function damping(page: Page, on: boolean): Promise<void> {
  return page.evaluate((on) => {
    window.orbeViewer.get().controls.enableDamping = on;
  }, on);
}

/** Writes `scene`, a copy of `block`'s scene, to `dir` as a project with the Block's files it
 * needs and the catalog's parts in its own `parts/`. */
function blockCopy(block: string, dir: string, files: readonly string[], scene: string): void {
  project(dir);
  mkdirSync(join(REPO, dir, "build"), { recursive: true });
  for (const file of files) copyFileSync(join(REPO, block, file), join(REPO, dir, file));
  writeFileSync(join(REPO, dir, "scene.jsonc"), scene);
}

/** The id of the scene the page draws, which a new scene message replaces. */
function drawn(page: Page): Promise<string> {
  return page.evaluate(() => window.orbeViewer.get().scene.getObjectByName("@btn1")?.uuid ?? "");
}

/** The intensity pixelGlow gives an addressable LED whose brightest channel is `peak`. */
function glowAt(peak: number): number {
  if (peak <= 0) return 0;
  if (peak >= 255) return 1;
  const linear = peak / 255;
  return linear < 0.0031308 ? linear * 12.92 : 1.055 * linear ** (1 / 2.4) - 0.055;
}

/** A page of its own on the session at `url`, whose addressable LEDs show `colour` in every frame
 * the session sends. `show` sets the colour, sends the page the last frame again, and waits until
 * the page draws it. */
async function forcedPixels(browser: Browser, url: string) {
  const context = await browser.newContext({ viewport: VIEW });
  await startCards(context, []);
  const page = await context.newPage();
  let colour: readonly number[] = [0, 0, 0];
  let last: { pixel_rgb: unknown[] } | null = null;
  let toPage: (text: string) => void = () => undefined;
  const forced = () => JSON.stringify({ ...last, pixel_rgb: last?.pixel_rgb.map(() => colour) ?? [] });
  await page.routeWebSocket(/\/session\?t=/, (ws) => {
    const server = ws.connectToServer();
    toPage = (text) => ws.send(text);
    server.onMessage((raw) => {
      const message = JSON.parse(String(raw)) as { type?: string; pixel_rgb: unknown[] };
      if (message.type !== "frame") {
        ws.send(raw);
        return;
      }
      last = message;
      ws.send(forced());
    });
  });
  await page.goto(url);
  const show = async (rgb: readonly number[]) => {
    colour = rgb;
    if (last !== null) toPage(forced());
    await page.waitForFunction((intensity) => {
      const glows: number[] = [];
      window.orbeViewer?.get().scene.getObjectByName("@ring")?.traverse((mesh: any) => {
        if (mesh.isMesh && mesh.material?.toneMapped === false) glows.push(mesh.material.emissiveIntensity);
      });
      return glows.length > 0 && glows.every((each) => Math.abs(each - intensity) < 1e-9);
    }, glowAt(Math.max(...rgb)));
  };
  return { context, page, show };
}

/** Points of the canvas, in device pixels from its bottom left as readPixels counts them, within
 * `margin` CSS pixels of `ref` on screen whose nearest surface is not `ref`'s own. The halo
 * around `ref` falls there. */
function haloPoints(page: Page, ref: string, margin: number): Promise<number> {
  return page.evaluate(
    ([ref, margin]) => {
      const { scene, camera, raycaster, size, gl } = window.orbeViewer!.get();
      const target = scene.getObjectByName(ref);
      const at = camera.position.clone();
      let [left, top, right, bottom] = [Infinity, Infinity, -Infinity, -Infinity];
      target.traverse((mesh: any) => {
        if (!mesh.isMesh || !mesh.visible) return;
        mesh.geometry.computeBoundingBox();
        const { min, max } = mesh.geometry.boundingBox;
        for (const corner of [0, 1, 2, 3, 4, 5, 6, 7]) {
          at.set(corner & 1 ? max.x : min.x, corner & 2 ? max.y : min.y, corner & 4 ? max.z : min.z).applyMatrix4(mesh.matrixWorld).project(camera);
          const x = ((at.x + 1) / 2) * size.width;
          const y = ((1 - at.y) / 2) * size.height;
          [left, top, right, bottom] = [Math.min(left, x), Math.min(top, y), Math.max(right, x), Math.max(bottom, y)];
        }
      });
      const within = (object: any) => {
        for (let up = object; up !== null; up = up.parent) if (up === target) return true;
        return false;
      };
      const canvas = gl.domElement;
      const scale = canvas.width / canvas.clientWidth;
      const points: number[] = [];
      for (let y = Math.max(0, top - margin); y < Math.min(size.height, bottom + margin); y += 2) {
        for (let x = Math.max(0, left - margin); x < Math.min(size.width, right + margin); x += 2) {
          raycaster.setFromCamera({ x: (x / size.width) * 2 - 1, y: -(y / size.height) * 2 + 1 }, camera);
          const hit = raycaster.intersectObjects(scene.children, true).find((each: any) => each.object.visible);
          if (hit !== undefined && within(hit.object)) continue;
          points.push(Math.round(x * scale) + (canvas.height - 1 - Math.round(y * scale)) * canvas.width);
        }
      }
      window.orbeHalo = { points };
      return points.length;
    },
    [ref, margin] as const,
  );
}

/** The page's next drawn frame against the one the previous call kept. `changed` counts the
 * canvas's pixels with a channel more than 2 levels of 255 from the previous frame's, and `most`
 * is the largest difference in any channel. `halo` sums how much brighter each of `haloPoints`'s
 * points is than in the first frame kept, over its three channels. */
function frameAgainst(page: Page): Promise<{ changed: number; most: number; halo: number }> {
  return page.evaluate(
    () =>
      new Promise<{ changed: number; most: number; halo: number }>((resolve, reject) => {
        const get = window.orbeViewer!.get;
        const state = get();
        // Priority 2 runs after the effect composer, at 1, has drawn the frame.
        const stop = state.internal.subscribe(
          {
            current: () => {
              stop();
              const gl = state.gl.getContext();
              const canvas = state.gl.domElement;
              const now = new Uint8Array(canvas.width * canvas.height * 4);
              gl.bindFramebuffer(gl.FRAMEBUFFER, null);
              gl.readPixels(0, 0, canvas.width, canvas.height, gl.RGBA, gl.UNSIGNED_BYTE, now);
              const kept = window.orbeHalo!;
              const first = kept.first ?? now;
              const last = kept.last ?? now;
              let changed = 0;
              let most = 0;
              for (let pixel = 0; pixel < now.length; pixel += 4) {
                const diff = Math.max(Math.abs(now[pixel]! - last[pixel]!), Math.abs(now[pixel + 1]! - last[pixel + 1]!), Math.abs(now[pixel + 2]! - last[pixel + 2]!));
                if (diff > 2) changed += 1;
                most = Math.max(most, diff);
              }
              let halo = 0;
              for (const point of kept.points) {
                for (let channel = 0; channel < 3; channel += 1) halo += Math.max(0, now[point * 4 + channel]! - first[point * 4 + channel]!);
              }
              kept.first = first;
              kept.last = now;
              resolve({ changed, most, halo });
            },
          },
          2,
          { getState: get },
        );
        setTimeout(() => reject(new Error("the page drew no frame")), 10_000);
      }),
  );
}

test.describe("live session", () => {
  let context: BrowserContext;
  let page: Page;
  let logs: string[] = [];
  let env: NodeJS.ProcessEnv = process.env;
  let session = { ok: false, url: null as string | null, error: null as unknown, runtime: "" };
  /** Every press and release the page sent, in order. */
  const sent: string[] = [];

  const orbe = (...args: string[]): OrbeEnvelope => orbeJson(process.env.ORBE ?? "", args, env);

  test.beforeAll(async ({ browser }) => {
    session = headedSession();
    env = { ...process.env, XDG_RUNTIME_DIR: session.runtime };
    delete env.ORBE_SESSION;
    delete env.ORBE_VIEWER_DIR;
    context = await browser.newContext({ viewport: VIEW });
    // No card covers the scene, so a drag orbits where the test aims it.
    await startCards(context, []);
    page = await context.newPage();
    logs = collectLogs(page, "all");
    page.on("websocket", (socket) =>
      socket.on("framesent", ({ payload }) => {
        const { cmd, ref } = JSON.parse(String(payload)) as { cmd: string; ref?: string };
        if (cmd === "press" || cmd === "release") sent.push(`${cmd} ${ref}`);
      }),
    );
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
    expect(await page.locator('[data-testid="world-light"]').count()).toBe(0);
    await shot(page, "headed-opened");
  });

  test("window.orbeFixture is absent", async () => {
    expect(await page.evaluate(() => !("orbeFixture" in window))).toBe(true);
  });

  test("`orbe render` stands where the page's camera stands and draws what the page draws", async () => {
    await stageTheme(page, "dark");
    await viewSettled(page);
    const compared = await renderAgainstPage(page, orbe, join(REPO, ".scratch/headed/render.png"));
    expect(compared.camera).toBeLessThan(0.01);
    // Measured on SwiftShader: a mean of 1.8 levels, and 0.8% of pixels more than 48 apart,
    // along edges the two anti-alias apart.
    expect(compared.mean, JSON.stringify(compared)).toBeLessThan(4);
    expect(compared.far, JSON.stringify(compared)).toBeLessThan(0.02);
    // The worst cell measured 60 levels, on the metal USB socket, whose reflections the two
    // draw apart. A missing wire measured 218, a wire green and not purple 109, a missing
    // header 196 and the button one column over 181, which the two bars above all let pass.
    expect(compared.worst[0]!.by, JSON.stringify(compared)).toBeLessThan(WORST_CELL);
    await shot(page, "headed-render-compare");
  });

  test("play runs the session: `orbe get` sees it playing past t = 0", async () => {
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
    await expect.poll(() => orbe("get", "@led1").t_ms ?? 0, { timeout: 10_000 }).toBeGreaterThan(0);
    const before = orbe("get", "@led1");
    expect({ state: before.state, past: (before.t_ms ?? 0) > 0 }).toEqual({ state: "playing", past: true });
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
    const lit = orbe("get", "@led1");
    const read = (lit.data?.value?.i ?? 0) / LED_FULL_A;
    expect({ paused: paused.ok, state: lit.data?.value?.state }).toEqual({ paused: true, state: "lit" });
    // The glow before pause already matches the held current, so wait for paused frames to be drawn first.
    await twoFrames(page);
    await expect.poll(async () => Math.abs((await ledGlow(page)) - read) / read, { timeout: 10_000 }).toBeLessThanOrEqual(0.05);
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
    await expect.poll(async () => moved(await cameraOf(page), framed)).toBeGreaterThan(5);
    const orbited = await cameraOf(page);
    const before = await drawn(page);
    expect(orbe("open", SCENE).ok).toBe(true);
    await expect.poll(() => drawn(page), { timeout: 30_000 }).not.toBe(before);
    await page.waitForTimeout(500);
    const after = await cameraOf(page);
    expect(moved(after, orbited), JSON.stringify({ orbited, after })).toBeLessThan(1e-6);
    await shot(page, "headed-reopened");
  });

  test("`orbe open` drops a button held on the board or in the bar, and the lift sends nothing", async () => {
    const name = (orbe("get", "@led1") as OrbeEnvelope & { session?: string }).session ?? "";
    const bar = await page.getByTestId("hold-to-press").boundingBox();
    if (bar === null) throw new Error("no Hold to press");
    const board = await pointOn(page, "@btn1", "stem");
    const hold = { x: bar.x + bar.width / 2, y: bar.y + bar.height / 2 };
    // The last scene has no button, so the bar's goes from under the hand.
    for (const [at, next] of [[board, SCENE], [hold, SCENE], [hold, "blocks/nano-led-fade/scene.jsonc"]] as const) {
      const from = sent.length;
      const before = await drawn(page);
      await page.mouse.move(at.x, at.y);
      await page.mouse.down();
      await expect.poll(() => sent.slice(from)).toEqual(["press @btn1"]);
      expect(orbe("open", next, "--session", name).ok).toBe(true);
      await expect.poll(() => drawn(page), { timeout: 30_000 }).not.toBe(before);
      await page.mouse.up();
      await twoFrames(page);
      expect(sent.slice(from)).toEqual(["press @btn1"]);
      expect(await textOf(page, "errors")).toBeNull();
    }
    await expect(page.getByTestId("hold-to-press")).toHaveCount(0);
    expect(orbe("open", SCENE, "--session", name).ok).toBe(true);
    await expect(page.getByTestId("hold-to-press")).toBeVisible({ timeout: 30_000 });
  });

  test("`orbe open` of the same scene with a model the page has not loaded keeps the camera too", async () => {
    await damping(page, false);
    const framed = await cameraOf(page);
    await page.mouse.move(150, 600);
    await page.mouse.down();
    await page.mouse.move(110, 620, { steps: 8 });
    await page.mouse.up();
    await expect.poll(async () => moved(await cameraOf(page), framed)).toBeGreaterThan(5);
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
      await expect.poll(async () => moved(await cameraOf(page), orbited), { timeout: 10_000 }).toBeGreaterThan(5);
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

  test("an addressable LED's halo grows with its brightness a level at a time", async ({ browser }) => {
    // It draws the ring in 30 colours, which takes about three minutes on two cores.
    test.setTimeout(360_000);
    const name = (orbe("get", "@bb") as OrbeEnvelope & { session?: string }).session ?? "";
    expect(orbe("open", "blocks/nano-neopixel-ring/scene.jsonc", "--session", name).ok).toBe(true);
    // Paused, the page draws one frame of the session's again and again, in the colour the test
    // gives every pixel.
    orbe("pause");
    // Two pages drawn in software starve each other, so the first stops drawing meanwhile.
    await page.goto("about:blank");
    const ring = await forcedPixels(browser, session.url ?? "");
    try {
      const { page: view, show } = ring;
      await view.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@ring") !== undefined, null, { timeout: 30_000 });
      await view.evaluate(() => {
        window.orbeViewer!.get().controls.enableDamping = false;
      });
      await viewSettled(view);
      await show([0, 0, 0]);
      const points = await haloPoints(view, "@ring", 60);
      expect(points).toBeGreaterThan(1000);
      const frame = (VIEW.width * VIEW.height) / 100;
      // Red from 0 to 255 in steps of 15, and a step of one level at each end and on the way.
      const ramp = Array.from({ length: 18 }, (_, k) => k * 15);
      const levels = [...new Set([...ramp, 1, 2, 63, 64, 127, 128, 191, 192, 253, 254])].sort((a, b) => a - b);
      const steps = [{ level: 0, ...(await frameAgainst(view)) }];
      for (const level of levels.slice(1)) {
        await show([level, 0, 0]);
        steps.push({ level, ...(await frameAgainst(view)) });
      }
      await shot(view, "headed-ring-red-255");
      const full = steps.at(-1)?.halo ?? 0;
      expect(full).toBeGreaterThan(points);
      const rises = steps.slice(1).map((step, k) => ({ ...step, from: steps[k]?.level ?? 0, rise: (step.halo - (steps[k]?.halo ?? 0)) / full }));
      // The halo never dims as the LED brightens, and no 15 levels add more than a fifth of it.
      expect(rises.filter(({ rise }) => rise < -0.01 || rise > 0.2)).toEqual([]);
      // One level more adds at most a fiftieth of the full halo, and changes under a hundredth of
      // the canvas by more than 2 levels.
      expect(rises.filter(({ level, from, changed, rise }) => level - from === 1 && (changed >= frame || rise > 0.02))).toEqual([]);
      const half = (steps.find(({ level }) => level === 128)?.halo ?? 0) / full;
      expect(half, JSON.stringify({ half, full })).toBeGreaterThan(0.3);
      expect(half, JSON.stringify({ half, full })).toBeLessThan(0.7);
      // The knob dial's warm, from 254 of 255 to 255.
      await show([254, 96, 0]);
      await frameAgainst(view);
      await shot(view, "headed-ring-warm-254");
      await show([255, 96, 0]);
      const top = await frameAgainst(view);
      await shot(view, "headed-ring-warm-255");
      expect(top.changed, JSON.stringify(top)).toBeLessThan(frame);
    } finally {
      await ring.context.close();
      await page.goto(session.url ?? "");
      await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@ring") !== undefined, null, { timeout: 30_000 });
    }
  });

  test("`orbe render` draws a turned knob, its lit LEDs and its screen as the page draws them", async () => {
    const name = (orbe("get", "@bb") as OrbeEnvelope & { session?: string }).session ?? "";
    expect(orbe("open", "blocks/knob-dial/scene.jsonc", "--session", name).ok).toBe(true);
    await page.waitForFunction(() => window.orbeViewer.get().scene.getObjectByName("@knob")?.getObjectByName("ring") !== undefined, null, {
      timeout: 60_000,
    });
    expect(orbe("step", "--until", 'serial contains "dial ready"', "--timeout", "2s").ok).toBe(true);
    // Five detents turn the ring a quarter, and the sketch draws 25 on the dial.
    expect(orbe("set", "@knob.detents", "5").ok).toBe(true);
    expect(orbe("step", "1000ms").ok).toBe(true);
    // The frame that turns the ring a quarter carries the dial's screen too.
    await page.waitForFunction(() => Math.abs(window.orbeViewer.get().scene.getObjectByName("@knob").getObjectByName("ring").quaternion.z) > 0.7, null, {
      timeout: 30_000,
    });
    const compared = await renderAgainstPage(page, orbe, join(REPO, ".scratch/headed/render-dial.png"));
    // Measured on SwiftShader: a mean of 1.5 levels, 0.05% of pixels more than 48 apart, and a
    // worst cell of 37 levels.
    expect(compared.camera).toBeLessThan(0.01);
    expect(compared.mean, JSON.stringify(compared)).toBeLessThan(4);
    expect(compared.far, JSON.stringify(compared)).toBeLessThan(0.02);
    expect(compared.worst[0]!.by, JSON.stringify(compared)).toBeLessThan(WORST_CELL);
    await shot(page, "headed-render-compare-dial");
  });

  for (const viewport of [VIEW, { width: 390, height: 844 }]) {
    test(`at ${viewport.width} px wide, a page opened after a warning shows it under Play, marks the part and counts it, and a press while paused says to press Play`, async ({ browser }) => {
      const text = readFileSync(join(REPO, SCENE), "utf8")
        .replace('"led1": {', '"r9": { "type": "resistor-axial", "resistance": "47" }, "led9": { "type": "led-5mm" }, "led1": {')
        .replace('"wires": [', '"wires": [["r9.a", "nano.5V"], ["r9.b", "led9.anode"], ["led9.cathode", "nano.GND"],');
      expect(text).toContain('"led9.cathode"');
      blockCopy("blocks/nano-button-led", BURNING, ["build/button.ino.hex"], text);
      const name = (orbe("get", "@bb") as OrbeEnvelope & { session?: string }).session ?? "";
      const context = await browser.newContext({ viewport });
      try {
        const opened = orbe("open", `${BURNING}/scene.jsonc`, "--session", name);
        expect(opened.ok, JSON.stringify(opened.error)).toBe(true);
        expect(orbe("step", "100ms").ok).toBe(true);
        // Two pages drawn in software starve each other, so the first stops drawing meanwhile.
        await page.goto("about:blank");
        const late = await context.newPage();
        await late.goto(session.url ?? "");
        await late.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@led9") !== undefined, null, { timeout: 30_000 });
        await expect(late.getByTestId("state")).toHaveText("paused", { timeout: 30_000 });
        await expect(late.getByTestId("project")).toHaveText("headed-burning");
        await expect(late.getByTestId("newest-warning")).toContainText("led9.");
        await expect(late.getByTestId("newest-warning")).toBeInViewport({ ratio: 1 });
        await expect(late.locator('[data-testid="chip-warnings"] [data-testid="badge"]')).toHaveText("2");
        await expect(late.getByTestId("chip-warnings")).toBeInViewport({ ratio: 1 });
        // The mark stands around the LED it names, wherever the camera draws it.
        const mark = late.getByTestId("warned-part");
        await expect(mark).toBeVisible();
        const middle = await late.evaluate(() => {
          const { scene, camera, size } = window.orbeViewer.get();
          const at = camera.position.clone();
          scene.getObjectByName("@led9").children[0].getWorldPosition(at);
          at.project(camera);
          return { x: ((at.x + 1) / 2) * size.width, y: ((1 - at.y) / 2) * size.height };
        });
        const box = await mark.boundingBox();
        expect(box !== null && middle.x > box.x && middle.x < box.x + box.width && middle.y > box.y && middle.y < box.y + box.height, JSON.stringify({ middle, box })).toBe(true);
        // The sketch prints nothing and the scene sets nothing.
        await expect(late.locator("[data-card]")).toHaveCount(0);
        await expect(late.getByTestId("chip-inputs")).toHaveCount(0);
        await expect(late.getByTestId("paused-press")).toHaveCount(0);
        await late.getByTestId("hold-to-press").click();
        await expect(late.getByTestId("paused-press")).toHaveText("Paused. Press Play first.");
        await shot(late, `headed-late-warning-${viewport.width}`);
        await late.getByTestId("play").click();
        await expect(late.getByTestId("paused-press")).toHaveCount(0);
        await late.getByTestId("newest-warning").click();
        await expect(late.getByTestId("warnings")).toContainText("led9.");
        expect(orbe("pause").ok).toBe(true);
      } finally {
        await context.close();
        await page.goto(session.url ?? "");
        await page.waitForSelector('[data-testid="state"]', { timeout: 30_000 });
        rmSync(join(REPO, BURNING), { recursive: true, force: true });
      }
    });
  }

  test("the page follows the last test run by itself, and its card points at a part no test read", async ({ browser }) => {
    test.setTimeout(360_000);
    const text = readFileSync(join(REPO, SCENE), "utf8");
    blockCopy("blocks/nano-button-led", TESTED, ["build/button.ino.hex"], text);
    const at = (name: string) => join(REPO, TESTED, name);
    mkdirSync(at("tests"));
    mkdirSync(at("firmware/button"), { recursive: true });
    copyFileSync(join(REPO, "blocks/nano-button-led/firmware/button/button.ino"), at("firmware/button/button.ino"));
    // A build writes the image after its sketch.
    const build = () => writeFileSync(at("build/button.ino.hex"), readFileSync(at("build/button.ino.hex")));
    build();
    // The project keeps the board itself, so its own two lights are read too.
    const presses = "open\nstep 100ms\npress @btn1\nstep 20ms\nexpect @nano.led_pwr lit\nexpect @nano.led_l.i < 1A\nexpect no diagnostics\n";
    writeFileSync(at("tests/a.test"), `${presses}expect @led1 lit\n`);
    writeFileSync(at("orbe.jsonc"), '{ "format": 1 }\n');
    const run = () => orbe("test", TESTED);
    const name = (orbe("get", "@bb") as OrbeEnvelope & { session?: string }).session ?? "";
    // Small, since the browser draws in software. The widths below cover the rest.
    const context = await browser.newContext({ viewport: { width: 800, height: 600 } });
    try {
      const opened = orbe("open", `${TESTED}/scene.jsonc`, "--session", name);
      expect(opened.ok, JSON.stringify(opened.error)).toBe(true);
      await page.goto("about:blank");
      const watch = await context.newPage();
      await watch.goto(session.url ?? "");
      const word = watch.getByTestId("tested");
      const says = (text: string) => expect(word).toHaveText(`Last test: ${text}`, { timeout: 30_000 });
      await says("not tested yet");
      expect(run().ok).toBe(true);
      await says("tested");
      await expect(watch.getByTestId("test-status")).toHaveText("Last test: tested");
      await expect(watch.getByTestId("bar")).not.toContainText("est");
      await shot(watch, "headed-tested-clean");

      writeFileSync(at("firmware/button/button.ino"), "void setup() {}\nvoid loop() {}\n");
      await says("changed since the test");
      expect(run().ok).toBe(true);
      await word.focus();
      await watch.keyboard.press("Enter");
      await expect(word).toHaveAttribute("aria-expanded", "true");
      const card = watch.getByTestId("test-card");
      await expect(card.getByTestId("test-why")).toContainText("The sketch is newer than the program build/button.ino.hex", { timeout: 30_000 });
      await expect(card.getByTestId("test-next")).toHaveText("Build the sketch, then run orbe open and orbe test.");
      await expect(card.getByTestId("test-row")).toHaveCount(0);
      await shot(watch, "headed-tested-not-built");

      build();
      writeFileSync(at("tests/a.test"), `# Presses the button.\n${presses}`);
      expect(run().ok).toBe(true);
      await says("led1 not checked");
      await expect(card.getByTestId("test-row")).toHaveText("Passed: a.testPresses the button.");
      await expect(watch.getByTestId("test-ago")).toHaveText("just now");
      const part = card.getByRole("button", { name: "Point at led1" });
      await part.click();
      const mark = watch.getByTestId("pointed-part");
      await expect(mark).toBeVisible();
      const around = async () => {
        const middle = await watch.evaluate(() => {
          const { scene, camera, size } = window.orbeViewer.get();
          const at = camera.position.clone();
          scene.getObjectByName("@led1").children[0].getWorldPosition(at);
          at.project(camera);
          return { x: ((at.x + 1) / 2) * size.width, y: ((1 - at.y) / 2) * size.height };
        });
        const box = await mark.boundingBox();
        const inside = box !== null && middle.x > box.x && middle.x < box.x + box.width && middle.y > box.y && middle.y < box.y + box.height;
        return inside ? "around led1" : JSON.stringify({ middle, box });
      };
      await expect.poll(around, { timeout: 30_000 }).toBe("around led1");
      await shot(watch, "headed-tested-never-checked");
      await part.click();
      await expect(mark).toHaveCount(0);

      writeFileSync(at("scene.jsonc"), text.replace('"resistance": "220"', '"resistance": "10"'));
      await says("changed since the test");
      expect(orbe("open", `${TESTED}/scene.jsonc`, "--session", name).ok).toBe(true);
      expect(run().ok).toBe(false);
      await says("1 test failed");
      await expect(card.locator("[data-outcome=failed]")).toContainText("rating.current");
      await shot(watch, "headed-tested-problems");
      await watch.setViewportSize({ width: 390, height: 844 });
      await expect(card).toBeVisible();
      await expect(word).toBeInViewport({ ratio: 1 });
      await watch.keyboard.press("h");
      await expect(word).toHaveCount(0);
      await expect(card).toHaveCount(0);
      await watch.keyboard.press("h");

      // A name about as long as orbe takes wraps inside the card, at each width.
      const long = `led_${"behind_the_front_panel_".repeat(2)}1`;
      writeFileSync(at("scene.jsonc"), text.replaceAll("led1", long));
      writeFileSync(at("tests/a.test"), presses);
      expect(orbe("open", `${TESTED}/scene.jsonc`, "--session", name).ok).toBe(true);
      expect(run().ok).toBe(true);
      await expect(word).toHaveAttribute("data-state", "unchecked", { timeout: 30_000 });
      const wide = card.getByRole("button", { name: `Point at ${long}` });
      for (const width of [320, 390, 1000, VIEW.width]) {
        await watch.setViewportSize({ width, height: 844 });
        await expect(wide).toBeVisible();
        const over = await card.evaluate((node) => {
          const right = node.getBoundingClientRect().right;
          const past = [...node.querySelectorAll("*")].filter((each) => each.getBoundingClientRect().right > right + 0.5);
          return { past: past.map((each) => each.textContent), scrolls: node.scrollWidth - node.clientWidth };
        });
        expect(over, `at ${width} px`).toEqual({ past: [], scrolls: 0 });
        const shown = await watch.evaluate(() => {
          const box = (id: string) => document.querySelector(`[data-testid=${id}]`)?.getBoundingClientRect();
          const [name, word, clock] = [box("project"), box("tested"), box("clock")];
          if (name === undefined || word === undefined || clock === undefined) return "one is missing";
          // The word is taller than its text, and gives its line back what that does not need.
          const [top, bottom] = [word.top + 6, word.bottom - 6];
          const beside = word.left >= name.right - 0.5 || top >= name.bottom - 0.5;
          const apart = word.right <= clock.left + 0.5 || bottom <= clock.top + 0.5 || top >= clock.bottom - 0.5;
          return beside && apart && word.height >= 36 && word.right <= window.innerWidth ? "fits" : JSON.stringify({ name, word, clock });
        });
        expect(shown, `at ${width} px`).toBe("fits");
        if (width === 320) await shot(watch, "headed-tested-long-name-320");
      }
    } finally {
      await context.close();
      await page.goto(session.url ?? "");
      await page.waitForSelector('[data-testid="state"]', { timeout: 30_000 });
      rmSync(join(REPO, TESTED), { recursive: true, force: true });
    }
  });

  test("the session refused no command the page sent", async () => {
    expect(await textOf(page, "errors")).toBeNull();
  });

  test("the page logged no error", () => {
    expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
  });

  test("a script put into a packed page asks for nothing, and a link still works", async ({ browser }) => {
    const folder = join(REPO, ".scratch/headed/pack");
    rmSync(folder, { recursive: true, force: true });
    mkdirSync(folder, { recursive: true });
    const drawn = orbe("draw", "blocks/nano-button-led/scene.jsonc", "--width", "300", "--out", join(folder, "a.png"));
    writeFileSync(join(folder, "style.css"), "p { color: rgb(1, 2, 3) }");
    writeFileSync(
      join(folder, "page.html"),
      '<!doctype html><html><head><link rel="stylesheet" href="style.css"></head><body><p>x</p><img src="a.png"><a href="https://shop.example/">shop</a></body></html>',
    );
    const out = join(folder, "one.html");
    expect([drawn.ok, orbe("pack", join(folder, "page.html"), "--out", out).ok]).toEqual([true, true]);
    const slipped =
      "<script>document.title = 'ran'; fetch('https://evil.example/a')</script>" +
      '<img src="https://evil.example/b" onerror="document.title = \'ran\'">' +
      '<link rel="stylesheet" href="https://evil.example/c"><iframe src="https://evil.example/d"></iframe>';
    writeFileSync(out, readFileSync(out, "utf8").replace("</body>", `${slipped}</body>`));

    const context = await browser.newContext();
    const packed = await context.newPage();
    const asked: string[] = [];
    await context.route(/^https?:/, (route) => {
      asked.push(route.request().url());
      return route.fulfill({ body: "shop" });
    });
    await packed.goto(`file://${out}`);
    await packed.waitForTimeout(500);
    const seen = await packed.evaluate(() => ({
      title: document.title,
      colour: getComputedStyle(document.querySelector("p")!).color,
      picture: document.images[0].naturalWidth,
    }));
    expect({ ...seen, asked }).toEqual({ title: "", colour: "rgb(1, 2, 3)", picture: 300, asked: [] });
    await packed.click("a");
    await packed.waitForURL("https://shop.example/");
    await context.close();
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
