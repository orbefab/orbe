import type { BrowserContext, Page } from "@playwright/test";
import { collectLogs, expect, openCard, type RepoBlock, shot, showBlock, startCards, test, textOf, viewSettled, waitBlockReady, waitState } from "../../../e2e/support";

const VIEW = { width: 1280, height: 720 };

// One Block per runtime the page drives: AVR in the Worker, the ESP32-S3, and the ESP32-S3 on a
// network. Each Block's own behaviour is its `orbe test` transcript's job, which the Rust tests
// run for every Block.
const BLOCKS: RepoBlock[] = [
  { id: "nano-button-led", kind: "button" },
  { id: "devkitc-button-led", kind: "rgb" },
  { id: "devkitc-wifi-mqtt-relay", kind: "network" },
];

// Parallel, so the Blocks run side by side. Each describe shares one page and stays in default
// mode, so its tests stay together on one worker.
test.describe.configure({ mode: "parallel" });

for (const block of BLOCKS) {
  test.describe(block.id, () => {
    test.describe.configure({ mode: "default" });
    let context: BrowserContext;
    let page: Page;
    let logs: string[] = [];

    test.beforeAll(async ({ browser, host }) => {
      context = await browser.newContext({ viewport: VIEW });
      page = await context.newPage();
      logs = collectLogs(page, "all");
      await page.goto(`${host.base}/?block=${block.id}`);
      await waitBlockReady(page, block.kind);
      await waitState(page, "paused");
    });

    test.afterAll(async () => {
      await context?.close();
    });

    test("opens paused in the Worker, plays, and shows what it does", async () => {
      expect(await textOf(page, "time")).toBe("t = 0.000000 s");
      expect(await page.evaluate(() => !("orbeFixture" in window))).toBe(true);
      await shot(page, `${block.id}-opened`);
      await showBlock(page, block, null);
      expect(await textOf(page, "errors")).toBeNull();
    });

    if (block.kind === "network") {
      test("the Network card lists what the board did on the network, its MQTT publish too, as `orbe step` does", async () => {
        await openCard(page, "network");
        const card = page.locator('[data-testid="network"]');
        for (const line of ["dhcp board 192.168.1.100", "mqtt board connected as devkitc-relay", "mqtt board sub cmd/relay", "mqtt board pub state/relay off"]) {
          await expect(card, line).toContainText(line, { timeout: 60_000 });
        }
        const lines = await page.locator('[data-testid="network-line"]').allTextContents();
        expect(lines.every((line) => /^\d+\.\d{3} s \S/.test(line)), lines.join("\n")).toBe(true);
        await shot(page, `${block.id}-network`);
      });
    }

    test("the page logged no error", () => {
      expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
    });
  });
}

/** Notes where the picture stands on each frame the browser draws from now on. */
const watchPicture = (page: Page) =>
  page.evaluate(() => {
    window.places = new Set<string>();
    const look = () => {
      const { camera } = window.orbeViewer!.get();
      window.places.add([...camera.matrixWorld.elements, ...camera.projectionMatrix.elements].map((value: number) => value.toFixed(4)).join());
      requestAnimationFrame(look);
    };
    look();
  });
const placesSeen = (page: Page): Promise<number> => page.evaluate(() => window.places.size);

test.describe("the current in the wires", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let logs: string[] = [];

  test.beforeAll(async ({ browser, host }) => {
    context = await browser.newContext({ viewport: { width: 420, height: 640 }, reducedMotion: "reduce" });
    await startCards(context, ["serial"]);
    page = await context.newPage();
    logs = collectLogs(page, "all");
    await page.goto(`${host.base}/?block=nano-dc-motor-mosfet`);
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("stage-wires") !== undefined, null, { timeout: 120_000 });
    await waitState(page, "paused");
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("a motor that goes on and off with the Serial card open never moves the picture", async () => {
    await expect(page.getByTestId("current-note")).toHaveCount(0);
    await page.keyboard.press("c");
    await expect(page.getByTestId("current-note")).toBeVisible();
    // What the page fits after a person's change comes to rest first.
    await page.waitForTimeout(1500);
    await viewSettled(page);
    await watchPicture(page);
    const note = await page.getByTestId("current-note").boundingBox();
    const motor = page.getByTestId("current-list").getByRole("listitem").filter({ hasText: "motor.-" });
    await expect(motor).not.toContainText("mA");
    await page.getByTestId("play").click();
    await expect(motor).toContainText(/\d mA/, { timeout: 60_000 });
    // The sketch says when it turns the motor off, and when on again.
    const serial = page.getByTestId("serial");
    await expect(serial).toContainText("duty=0", { timeout: 60_000 });
    await expect(serial).toContainText("duty=128", { timeout: 60_000 });
    await expect(motor).toContainText(/\d mA/, { timeout: 60_000 });
    await page.getByTestId("play").click();
    await waitState(page, "paused");
    expect(await placesSeen(page)).toBe(1);
    expect(await page.getByTestId("current-note").boundingBox()).toEqual(note);
    await shot(page, "current-motor-phone");
  });

  test("a tap on a wire says its current and opens no card, and C hides it all", async () => {
    // The middle of the red wire from the 6 V rail to the motor.
    const at = await page.evaluate(() => {
      const { scene, camera, size } = window.orbeViewer!.get();
      const wire = scene.getObjectByName("stage-wires").children[7].children[0];
      const { position } = wire.geometry.attributes;
      const middle = camera.position.clone().set(0, 0, 0);
      const ring = Math.floor(position.count / 18) * 9;
      for (let k = ring; k < ring + 8; k += 1) middle.add(camera.position.clone().fromBufferAttribute(position, k).divideScalar(8));
      middle.project(camera);
      return { x: ((middle.x + 1) / 2) * size.width, y: ((1 - middle.y) / 2) * size.height };
    });
    await page.mouse.move(at.x, at.y);
    await expect(page.getByTestId("current-words")).toContainText("motor.+");
    await page.mouse.click(at.x, at.y);
    await expect(page.locator("[data-card=part]")).toHaveCount(0);
    await page.keyboard.press("c");
    for (const id of ["current-note", "current-numbers", "current-words"]) await expect(page.getByTestId(id)).toHaveCount(0);
    expect(await page.evaluate(() => window.orbeViewer!.get().scene.getObjectByName("stage-current") === undefined)).toBe(true);
    expect(logs.filter((line) => line.startsWith("pageerror"))).toEqual([]);
  });
});

test.describe("missing block", () => {
  test.describe.configure({ mode: "default" });
  let context: BrowserContext;
  let page: Page;
  let logs: string[] = [];

  test.beforeAll(async ({ browser, host }) => {
    context = await browser.newContext({ viewport: VIEW });
    page = await context.newPage();
    logs = collectLogs(page, "all");
    await page.goto(`${host.base}/?block=no-such-block`);
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("a Block the registry lacks ends the session and says why", async () => {
    await page.waitForSelector('[data-testid="closed"]', { timeout: 10_000 });
    expect(await textOf(page, "closed")).toBe("the session ended: the Block did not load: the registry has no no-such-block");
  });

  test("the page logged no error", () => {
    expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
  });
});

test.describe("speed indicator", () => {
  test("shows simulated time over wall time while playing below 1x, and hides it at 1x and when paused", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: VIEW });
    const page = await context.newPage();
    const logs = collectLogs(page, "all");
    try {
      let send: ((message: unknown) => void) | null = null;
      await page.routeWebSocket(/\/session\?t=/, (ws) => {
        send = (message) => ws.send(JSON.stringify(message));
        send({
          type: "scene",
          session: "speed",
          scene_hash: "speed",
          instances: [],
          parts: {},
          wires: [],
          channels: { horns: [], leds: [], pins: [], pixels: [], switches: [] },
          built: { instances: [], slides: [], sliders: [], turns: [], wires: [], boxes: [] },
        });
      });
      // The page reads wall time from performance.now, which the fake clock drives. Paused, it
      // moves only when the test runs it on.
      await page.clock.install({ time: 0 });
      await page.goto(`${host.base}/#t=${"0".repeat(64)}`);
      await page.clock.pauseAt(1000);

      let seq = 0;
      let t_ps = 100_000_000_000;
      /** Lets `wallMs` of wall time pass, then sends a frame `simMs` of simulated time on, and
       * waits until the page shows it. */
      const frame = async (wallMs: number, simMs: number, state: string, ratio?: number) => {
        await page.clock.runFor(wallMs);
        t_ps += simMs * 1_000_000_000;
        send!({ type: "frame", seq: seq++, t_ps, state, pins: [], led_a: [], switches: [], pixel_rgb: [], ratio, diagnostics: 0 });
        await expect(page.locator('[data-testid="time"]')).toHaveText(`t = ${(t_ps / 1e12).toFixed(6)} s`);
        await expect(page.locator('[data-testid="state"]')).toHaveText(state);
      };
      const speed = page.locator('[data-testid="speed"]');

      // A bursty run: each frame comes from a quick tick whose own ratio is 1, but the run
      // advances 0.6 s of simulated time per second of wall time.
      await frame(0, 0, "playing", 1);
      await frame(500, 300, "playing", 1);
      await expect(speed).toHaveCount(0);
      for (let i = 0; i < 4; i++) await frame(500, 300, "playing", 1);
      await expect(speed).toHaveText("0.60x");

      // Back at real time: shown while the last two seconds still hold the slow stretch.
      await frame(1000, 1000, "playing", 1);
      await expect(speed).toHaveText("0.80x");
      await frame(1000, 1000, "playing", 1);
      await expect(speed).toHaveCount(0);

      // Slow again, then paused: the pause hides it.
      for (let i = 0; i < 4; i++) await frame(1000, 70, "playing", 1);
      await expect(speed).toHaveText("0.07x");
      await frame(100, 0, "paused");
      await expect(speed).toHaveCount(0);
      expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
    } finally {
      await context.close();
    }
  });
});

test.describe("live param controls", () => {
  test("the list has a slider for a distance, a switch, two buttons for a turn with no end, and one Lean for the six values of a tilt chip", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: VIEW });
    await startCards(context, ["inputs"]);
    const page = await context.newPage();
    const logs = collectLogs(page, "all");
    const sent: { ref: string; value: number | boolean }[] = [];
    const params = [
      { ref: "@us1.distance", unit: "m", min: 0.02, max: 4, step: 0.01, start: 0.5 },
      { ref: "@pir1.motion", unit: "", bool: true, start: 0 },
      { ref: "@enc1.detents", unit: "1", min: -2, max: 2, step: 1, start: 0 },
      { ref: "@imu1.ax", unit: "g", min: -16, max: 16, step: 0.01, start: 0 },
      { ref: "@imu1.ay", unit: "g", min: -16, max: 16, step: 0.01, start: 0 },
      { ref: "@imu1.az", unit: "g", min: -16, max: 16, step: 0.01, start: 1 },
      { ref: "@imu1.gx", unit: "deg/s", min: -250, max: 250, step: 0.5, start: 0 },
      { ref: "@imu1.gy", unit: "deg/s", min: -250, max: 250, step: 0.5, start: 0 },
      { ref: "@imu1.gz", unit: "deg/s", min: -250, max: 250, step: 0.5, start: 0 },
    ] as const;
    const state: number[] = params.map((p) => p.start);
    let seq = 0;
    try {
      await page.routeWebSocket(/\/session\?t=/, (ws) => {
        const push = (message: unknown) => ws.send(JSON.stringify(message));
        const pushFrame = () =>
          push({
            type: "frame",
            seq: seq++,
            t_ps: 0,
            state: "paused",
            pins: [],
            led_a: [],
            switches: [],
            pixel_rgb: [],
            params: [...state],
            diagnostics: 0,
          });
        ws.onMessage((raw) => {
          const msg = JSON.parse(String(raw)) as { id: number; cmd: string; ref?: string; value?: number | boolean };
          if (msg.cmd === "set" && msg.ref !== undefined && msg.value !== undefined) {
            sent.push({ ref: msg.ref, value: msg.value });
            const idx = params.findIndex((p) => p.ref === msg.ref);
            const accepted = msg.value;
            if (idx >= 0) state[idx] = Number(accepted);
            push({
              type: "reply",
              id: msg.id,
              reply: { ok: true, session: "live-controls", state: "paused", t_ms: 0, data: { ref: msg.ref, value: accepted, landed_ms: 0 } },
            });
            pushFrame();
            return;
          }
          push({ type: "reply", id: msg.id, reply: { ok: true, session: "live-controls", state: "paused", t_ms: 0 } });
          pushFrame();
        });
        push({
          type: "scene",
          session: "live-controls",
          scene_hash: "live-controls",
          instances: [],
          parts: {},
          wires: [],
          channels: { horns: [], leds: [], pins: [], pixels: [], switches: [] },
          built: { instances: [], slides: [], sliders: [], turns: [], wires: [], boxes: [] },
          params,
        });
        pushFrame();
      });

      await page.goto(`${host.base}/#t=${"0".repeat(64)}`);
      await waitState(page, "paused");

      // One line each, called after what it is. The turns the tilt chip feels have none.
      await expect(page.getByTestId("input")).toHaveText([/^Distance.*50 cm$/, /^Motion.*off$/, /^Detents/, /^Lean/]);
      await expect(page.getByTestId("input-reset")).toHaveCount(0);

      const distance = page.locator('[data-testid="param-us1-distance-value"]');
      await page.getByRole("slider", { name: "Distance" }).focus();
      await page.keyboard.press("Home");
      await expect(distance).toHaveAttribute("data-frame", "0.02");
      await expect(distance).toHaveText("2 cm");
      await page.keyboard.press("End");
      await expect(distance).toHaveText("4 m");

      const motion = page.getByRole("switch", { name: "Motion" });
      await expect(motion).toHaveAttribute("aria-checked", "false");
      await motion.click();
      await expect(motion).toHaveAttribute("aria-checked", "true");
      await expect(page.locator('[data-testid="param-pir1-motion-value"]')).toHaveText("on");

      // Off at the upper bound, +2.
      const more = page.getByRole("button", { name: "More Detents" });
      const detents = page.locator('[data-testid="param-enc1-detents-value"]');
      await more.click();
      await expect(detents).toHaveAttribute("data-frame", "1");
      await more.click();
      await expect(detents).toHaveAttribute("data-frame", "2");
      await expect(more).toBeDisabled();
      await page.getByRole("button", { name: "Less Detents" }).click();
      await expect(detents).toHaveText("1");
      await expect(more).toBeEnabled();
      expect(sent).toEqual([
        { ref: "@us1.distance", value: 0.02 },
        { ref: "@us1.distance", value: 4 },
        { ref: "@pir1.motion", value: true },
        { ref: "@enc1.detents", value: 1 },
        { ref: "@enc1.detents", value: 2 },
        { ref: "@enc1.detents", value: 1 },
      ]);

      // On its right edge the chip feels gravity along x alone.
      await page.getByRole("slider", { name: "Lean to the side" }).focus();
      await page.keyboard.press("End");
      await expect(page.getByTestId("lean-side-value")).toHaveText("90° right");
      await expect.poll(() => state.slice(3).map((value) => value + 0)).toEqual([-1, 0, 0, 0, 0, 0]);

      // Each line that changed has a Reset of its own, and the lean one for both ways.
      await expect(page.getByTestId("input-reset")).toHaveCount(4);
      await page.getByRole("button", { name: "Reset Lean" }).click();
      await expect.poll(() => state).toEqual([4, 1, 1, ...params.slice(3).map((p) => p.start)]);
      for (const name of ["Distance", "Motion", "Detents"]) await page.getByRole("button", { name: `Reset ${name}` }).click();
      await expect.poll(() => state).toEqual(params.map((p) => p.start));
      await expect(page.getByTestId("input-reset")).toHaveCount(0);
      expect(await textOf(page, "errors")).toBeNull();
      expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
    } finally {
      await context.close();
    }
  });
});
