import type { BrowserContext, Page } from "@playwright/test";
import { collectLogs, expect, repoBlocks, shot, showBlock, test, textOf, waitBlockReady, waitState } from "../../../e2e/support";

const VIEW = { width: 1280, height: 720 };

// Parallel, so CI can shard single Blocks. Each describe shares one page and stays in default
// mode, so its tests stay together on one shard.
test.describe.configure({ mode: "parallel" });

for (const block of repoBlocks()) {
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
      expect(await page.locator('[data-testid="world"]').count()).toBe(block.kind === "light" || block.kind === "serial" || block.kind === "temperature" || block.kind === "tmp36" ? 1 : 0);
      expect(await page.evaluate(() => !("orbeFixture" in window))).toBe(true);
      await shot(page, `${block.id}-opened`);
      await showBlock(page, block, false, null);
      expect(await textOf(page, "errors")).toBeNull();
    });

    test("the page logged no error", () => {
      expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
    });
  });
}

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
  test("shows the speed ratio while playing below 1x and hides it at 1x and when paused", async ({ browser, host }) => {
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
        });
        send({
          type: "frame",
          seq: 0,
          t_ps: 100_000_000_000,
          state: "playing",
          pins: [],
          led_a: [],
          switches: [],
          pixel_rgb: [],
          ratio: 0.07,
          diagnostics: 0,
        });
      });

      await page.goto(`${host.base}/#t=${"0".repeat(64)}`);
      await waitState(page, "playing");
      expect(await textOf(page, "speed")).toBe("0.07x");

      send!({
        type: "frame",
        seq: 1,
        t_ps: 116_000_000_000,
        state: "playing",
        pins: [],
        led_a: [],
        switches: [],
        pixel_rgb: [],
        ratio: 1,
        diagnostics: 0,
      });
      await expect(page.locator('[data-testid="speed"]')).toHaveCount(0);

      send!({
        type: "frame",
        seq: 2,
        t_ps: 132_000_000_000,
        state: "playing",
        pins: [],
        led_a: [],
        switches: [],
        pixel_rgb: [],
        ratio: 0.42,
        diagnostics: 0,
      });
      await expect(page.locator('[data-testid="speed"]')).toHaveText("0.42x");

      send!({
        type: "frame",
        seq: 3,
        t_ps: 132_000_000_000,
        state: "paused",
        pins: [],
        led_a: [],
        switches: [],
        pixel_rgb: [],
        diagnostics: 0,
      });
      await waitState(page, "paused");
      await expect(page.locator('[data-testid="speed"]')).toHaveCount(0);
      expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
    } finally {
      await context.close();
    }
  });
});

test.describe("live param controls", () => {
  test("renders slider with step/unit, bool toggle, detent stepper, and collapsible >2-input part group", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: VIEW });
    const page = await context.newPage();
    const logs = collectLogs(page, "all");
    const sent: { ref?: string; value?: number | boolean }[] = [];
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
    const state = params.map((p) => p.start);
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
            if (idx >= 0) state[idx] = typeof msg.value === "boolean" ? (msg.value ? 1 : 0) : msg.value;
          }
          push({ type: "reply", id: msg.id, reply: { ok: true, session: "live-controls", state: "paused", t_ps: 0 } });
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
          params,
        });
        pushFrame();
      });

      await page.goto(`${host.base}/#t=${"0".repeat(64)}`);
      await waitState(page, "paused");

      // Slider with unit & inclusive bounds, step snapping, and CLI-matching error.
      const distSlider = page.locator('[data-testid="param-us1-distance"]');
      await expect(distSlider).toHaveAttribute("type", "range");
      await expect(distSlider).toHaveAttribute("aria-valuetext", "0.5 m");
      const distValue = page.locator('[data-testid="param-us1-distance-value"]');
      await distValue.click();
      await distValue.fill("0.025");
      await distValue.press("Enter");
      await expect(page.locator('[data-testid="param-us1-distance-error"]')).toHaveText(
        "us1.distance moves in steps of 0.01 m from 0.02 m, not 0.025"
      );
      await distValue.fill("0.02");
      await distValue.press("Enter");
      await expect(distSlider).toHaveAttribute("aria-valuetext", "0.02 m");

      // Bool toggle switch.
      const motion = page.locator('[data-testid="param-pir1-motion"]');
      await expect(motion).toHaveAttribute("role", "switch");
      await expect(motion).toHaveAttribute("aria-checked", "false");
      await motion.click();
      await expect(motion).toHaveAttribute("aria-checked", "true");
      await expect(page.locator('[data-testid="param-pir1-motion-value"]')).toHaveText("true");

      // Detent stepper `-` / `+` buttons, disabled at inclusive upper bound +2.
      const inc = page.locator('[data-testid="param-enc1-detents-inc"]');
      const dec = page.locator('[data-testid="param-enc1-detents-dec"]');
      await inc.click();
      await expect(page.locator('[data-testid="param-enc1-detents-value"]')).toHaveValue("1");
      await inc.click();
      await expect(page.locator('[data-testid="param-enc1-detents-value"]')).toHaveValue("2");
      await expect(inc).toBeDisabled();
      await dec.click();
      await expect(page.locator('[data-testid="param-enc1-detents-value"]')).toHaveValue("1");
      await expect(inc).toBeEnabled();

      // 6-axis IMU (> 2 inputs) starts collapsed and expands on click to show units g and deg/s.
      const imuToggle = page.locator('[data-testid="param-group-imu1-toggle"]');
      await expect(imuToggle).toHaveAttribute("aria-expanded", "false");
      await expect(page.locator('[data-testid="param-imu1-ax"]')).toHaveCount(0);
      await imuToggle.click();
      await expect(imuToggle).toHaveAttribute("aria-expanded", "true");
      await expect(page.locator('[data-testid="param-imu1-ax"]')).toHaveAttribute("aria-valuetext", "0 g");
      await expect(page.locator('[data-testid="param-imu1-az"]')).toHaveAttribute("aria-valuetext", "1 g");
      await expect(page.locator('[data-testid="param-imu1-gz"]')).toHaveAttribute("aria-valuetext", "0 deg/s");

      expect(sent).toEqual([
        { ref: "@us1.distance", value: 0.02 },
        { ref: "@pir1.motion", value: true },
        { ref: "@enc1.detents", value: 1 },
        { ref: "@enc1.detents", value: 2 },
        { ref: "@enc1.detents", value: 1 },
      ]);
      expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
    } finally {
      await context.close();
    }
  });
});
