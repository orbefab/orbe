import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { BrowserContext, Page } from "@playwright/test";
import { collectLogs, expect, openCard, orbeJson, REPO, type RepoBlock, shot, showBlock, startCards, test, textOf, waitBlockReady, waitState } from "../../../e2e/support";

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
      expect(await page.locator('[data-testid="world-light"]').count()).toBe(0);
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
          built: { instances: [], slides: [], turns: [], wires: [], boxes: [] },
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
  test("renders a stepped number with its unit, a bool switch, a detent stepper, and a collapsible >2-input part group", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: VIEW });
    await startCards(context, ["inputs"]);
    const page = await context.newPage();
    const logs = collectLogs(page, "all");
    const sent: { ref?: string; value?: number | boolean | string }[] = [];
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
          const msg = JSON.parse(String(raw)) as { id: number; cmd: string; ref?: string; value?: number | boolean | string };
          if (msg.cmd === "set" && msg.ref !== undefined && msg.value !== undefined) {
            sent.push({ ref: msg.ref, value: msg.value });
            if (msg.ref === "@us1.distance" && msg.value === "0.025") {
              push({
                type: "reply",
                id: msg.id,
                reply: {
                  ok: false,
                  session: "live-controls",
                  state: "paused",
                  t_ps: 0,
                  error: {
                    code: "value",
                    message: "us1.distance moves in steps of 0.01 m from 0.02 m, not 0.025",
                    hint: "set us1.distance to a multiple of 0.01 m from 0.02 m",
                  },
                },
              });
              return;
            }
            const idx = params.findIndex((p) => p.ref === msg.ref);
            let accepted: number | boolean = msg.value === "50cm" ? 0.5 : typeof msg.value === "string" ? Number(msg.value) : msg.value;
            if (idx >= 0) state[idx] = typeof accepted === "boolean" ? (accepted ? 1 : 0) : accepted;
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
          built: { instances: [], slides: [], turns: [], wires: [], boxes: [] },
          params,
        });
        pushFrame();
      });

      await page.goto(`${host.base}/#t=${"0".repeat(64)}`);
      await waitState(page, "paused");

      // A number with its unit and inclusive bounds: typed text goes verbatim to the session, and
      // a refusal shows its message and the CLI's hint line.
      const distValue = page.locator('[data-testid="param-us1-distance-value"]');
      await expect(page.locator('label[for="param-us1-distance-value"]')).toHaveText("us1.distance (m)");
      await expect(distValue).toHaveValue("0.5");
      await distValue.click();
      await distValue.fill("0.025");
      await distValue.press("Enter");
      await expect(page.locator('[data-testid="param-us1-distance-error"]')).toHaveText(
        "us1.distance moves in steps of 0.01 m from 0.02 m, not 0.025"
      );
      await expect(page.locator('[data-testid="param-us1-distance-hint"]')).toHaveText(
        "hint: set us1.distance to a multiple of 0.01 m from 0.02 m"
      );
      expect(await textOf(page, "errors")).toBeNull();
      await distValue.fill("0.02");
      await distValue.press("Enter");
      await expect(distValue).toHaveValue("0.02");
      await distValue.fill("50cm");
      await distValue.press("Enter");
      await expect(distValue).toHaveValue("0.5");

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
      await expect(page.locator('[data-testid="param-imu1-ax-value"]')).toHaveValue("0");
      await expect(page.locator('label[for="param-imu1-ax-value"]')).toHaveText("ax (g)");
      await expect(page.locator('[data-testid="param-imu1-az-value"]')).toHaveValue("1");
      await expect(page.locator('label[for="param-imu1-gz-value"]')).toHaveText("gz (deg/s)");

      expect(sent).toEqual([
        { ref: "@us1.distance", value: "0.025" },
        { ref: "@us1.distance", value: "0.02" },
        { ref: "@us1.distance", value: "50cm" },
        { ref: "@pir1.motion", value: true },
        { ref: "@enc1.detents", value: 1 },
        { ref: "@enc1.detents", value: 2 },
        { ref: "@enc1.detents", value: 1 },
      ]);
      expect(await textOf(page, "errors")).toBeNull();
      expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
    } finally {
      await context.close();
    }
  });

  test("typed values on a real headed test_live session match orbe set for every case", async ({ browser }) => {
    const targetDir = process.env.CARGO_TARGET_DIR ?? join(REPO, "target");
    const orbe = process.env.ORBE_TEST_LIVE ?? join(targetDir, "debug", "orbe");
    if (!existsSync(orbe)) {
      if (process.env.ORBE_TEST_LIVE !== undefined) throw new Error(`No orbe at ${orbe}`);
      test.skip(true, `No orbe binary at ${orbe}; build with cargo build -p orbe --features test-live`);
    }

    const fixture = mkdtempSync(join(tmpdir(), "orbe-test-live-"));
    const runtime = mkdtempSync(join(tmpdir(), "orbe-test-live-rt-"));
    const env: NodeJS.ProcessEnv = {
      ...process.env,
      XDG_RUNTIME_DIR: runtime,
      ORBE_VIEWER_DIR: join(REPO, "apps/viewer/dist"),
    };
    delete env.ORBE_SESSION;

    writeFileSync(
      join(fixture, "supply.jsonc"),
      JSON.stringify({
        format: 1,
        pins: { pos: [1], neg: [2] },
        model: { kind: "voltage_source", voltage: { value: 5, unit: "V", source: "user" }, pins: { p: "pos", n: "neg" } },
      }),
    );
    writeFileSync(
      join(fixture, "resistor.jsonc"),
      JSON.stringify({
        format: 1,
        pins: { a: [1], b: [2] },
        model: {
          kind: "resistor",
          resistance: { value: 10_000, unit: "ohm", source: "user" },
          ratings: { power: null },
          pins: { a: "a", b: "b" },
        },
      }),
    );
    writeFileSync(
      join(fixture, "sensor.jsonc"),
      JSON.stringify({
        format: 8,
        part: "test-sensor",
        version: "0.1.0",
        title: "Test live sensor",
        license: "MIT",
        pins: { VCC: [1], GND: [2], OUT0: [3], OUT1: [4], IN: [5] },
        params: {
          distance: { unit: "m", min: 0.02, max: 4, step: 0.01, default: 0.5, sets: "/distance", live: true },
          motion: { bool: true, default: false, sets: "/motion", live: true },
        },
        model: {
          kind: "test_live",
          pins: { VCC: "VCC", GND: "GND", OUT0: "OUT0", OUT1: "OUT1", IN: "IN" },
          distance: { value: 0.5, unit: "m", source: "user" },
          motion: { value: 0, unit: "1", source: "user" },
        },
      }),
    );
    writeFileSync(
      join(fixture, "enc.jsonc"),
      JSON.stringify({
        format: 8,
        part: "test-enc",
        version: "0.1.0",
        title: "Test live stepper",
        license: "MIT",
        pins: { VCC: [1], GND: [2], OUT0: [3], OUT1: [4], IN: [5] },
        params: {
          detents: { unit: "1", min: 0, max: 1, step: 1, default: 0, sets: "/motion", live: true },
        },
        model: {
          kind: "test_live",
          pins: { VCC: "VCC", GND: "GND", OUT0: "OUT0", OUT1: "OUT1", IN: "IN" },
          distance: { value: 0.5, unit: "m", source: "user" },
          motion: { value: 0, unit: "1", source: "user" },
        },
      }),
    );
    writeFileSync(
      join(fixture, "scene.jsonc"),
      JSON.stringify({
        format: 1,
        parts: {
          vcc: { type: "./supply.jsonc" },
          r0: { type: "./resistor.jsonc" },
          sensor1: { type: "./sensor.jsonc", distance: 1.5, motion: false },
          enc1: { type: "./enc.jsonc", detents: 0 },
        },
        wires: [
          ["vcc.pos", "sensor1.VCC"],
          ["vcc.neg", "sensor1.GND"],
          ["vcc.neg", "sensor1.IN"],
          ["sensor1.OUT0", "r0.a"],
          ["r0.b", "vcc.neg"],
          ["vcc.pos", "enc1.VCC"],
          ["vcc.neg", "enc1.GND"],
          ["vcc.neg", "enc1.IN"],
        ],
        ground: "vcc.neg",
      }),
    );

    const opened = orbeJson(orbe, ["open", join(fixture, "scene.jsonc"), "--headed", "--no-browser"], env);
    if (!opened.ok) {
      rmSync(fixture, { recursive: true, force: true });
      rmSync(runtime, { recursive: true, force: true });
      if (process.env.ORBE_TEST_LIVE === undefined && JSON.stringify(opened).includes("test_live")) {
        test.skip(true, "orbe was built without --features test-live");
      }
      expect(opened.ok, JSON.stringify(opened)).toBe(true);
    }

    const context = await browser.newContext({ viewport: VIEW });
    await startCards(context, ["inputs"]);
    const page = await context.newPage();
    const logs = collectLogs(page, "all");
    try {
      await page.goto(opened.data?.url ?? "");
      await waitState(page, "paused");
      const distValue = page.locator('[data-testid="param-sensor1-distance-value"]');
      const distError = page.locator('[data-testid="param-sensor1-distance-error"]');
      await expect(distValue).toHaveAttribute("data-frame", "1.5", { timeout: 10_000 });

      const cases = ["0.0250", "5.0", "2.5e-2", "50cm", "+1", ".5", "1.", "0x10", "abc"] as const;
      for (const typed of cases) {
        await distValue.click();
        await distValue.fill(typed);
        await distValue.press("Enter");
        if (typed === "50cm") {
          await expect(distValue).toHaveAttribute("data-frame", "0.5", { timeout: 10_000 });
          await expect(distValue).toHaveValue("0.5");
          await expect(distError).toHaveCount(0);
          expect(orbeJson(orbe, ["step", "1ms"], env).ok).toBe(true);
          expect(orbeJson(orbe, ["get", "@sensor1.distance"], env).data?.value).toBe(0.5);
          const cli = orbeJson(orbe, ["set", "@sensor1.distance", typed], env);
          expect(cli.ok).toBe(true);
          expect(cli.data?.value).toBe(0.5);
        } else {
          const cli = orbeJson(orbe, ["set", "@sensor1.distance", typed], env);
          expect(cli.ok).toBe(false);
          await expect(distError).toHaveText(cli.error?.message ?? "", { timeout: 10_000 });
          await distValue.press("Escape");
          await expect(distError).toHaveCount(0);
        }
      }

      // Stepper also sends typed text to the session and shows its exact refusal.
      const encValue = page.locator('[data-testid="param-enc1-detents-value"]');
      const encError = page.locator('[data-testid="param-enc1-detents-error"]');
      await encValue.click();
      await encValue.fill("+1");
      await encValue.press("Enter");
      const encCli = orbeJson(orbe, ["set", "@enc1.detents", "+1"], env);
      expect(encCli.ok).toBe(false);
      await expect(encError).toHaveText(encCli.error?.message ?? "", { timeout: 10_000 });
      await encValue.press("Escape");

      const errors = await textOf(page, "errors");
      expect((errors ?? "").split("\n").filter((line) => line.startsWith("set "))).toEqual([]);
      expect(logs.some((line) => line.startsWith("pageerror"))).toBe(false);
    } finally {
      await context.close();
      try {
        orbeJson(orbe, ["close"], env);
      } catch {
        // Ignore if already closed.
      }
      rmSync(fixture, { recursive: true, force: true });
      rmSync(runtime, { recursive: true, force: true });
    }
  });
});
