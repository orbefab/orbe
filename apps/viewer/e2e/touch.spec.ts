import type { BrowserContext, Page } from "@playwright/test";
import { collectLogs, expect, headedSession, orbeJson, shot, startCards, test, waitState, type OrbeEnvelope } from "../../../e2e/support";

// e2e/touch/scene.jsonc: a round 360 x 360 panel `@lcd` whose glass a CST816 `@tp` covers, on an
// ESP32-S3 that prints `touch f=<fingers> x=<x> y=<y>` each time the controller's INT falls.

const VIEW = { width: 1280, height: 720 };
/** The touch controller's report period, `TOUCH_REPORT` in packages/session. */
const REPORT_PS = 10_000_000_000;
/** Past the least time a touch lasts and the least gap after it, `PAGE_PRESS` in packages/session
 * twice, and the 20 ms the firmware takes to print. */
const SETTLES = "180ms";

interface Sent {
  readonly id: number;
  readonly cmd: string;
  readonly ref?: string;
  readonly x?: number;
  readonly y?: number;
}

/** Where pixel (x, y) of `@lcd`'s 360 x 360 image is on the page: the centre of that pixel on
 * the glass node's top face, which the image spans from its +y edge down. */
function pixelAt(page: Page, x: number, y: number): Promise<{ x: number; y: number }> {
  return page.evaluate(
    ([x, y]) => {
      const { scene, camera, size } = window.orbeViewer.get();
      let mesh;
      scene
        .getObjectByName("@lcd")
        ?.getObjectByName("glass")
        ?.traverse((object) => {
          if (object.isMesh && mesh === undefined) mesh = object;
        });
      if (mesh === undefined) throw new Error("no @lcd glass");
      mesh.geometry.computeBoundingBox();
      const box = mesh.geometry.boundingBox;
      const local = box.max.clone();
      local.x = box.min.x + ((x + 0.5) / 360) * (box.max.x - box.min.x);
      local.y = box.max.y - ((y + 0.5) / 360) * (box.max.y - box.min.y);
      const at = mesh.localToWorld(local).project(camera);
      const rect = document.querySelector("canvas").getBoundingClientRect();
      return { x: rect.left + ((at.x + 1) / 2) * size.width, y: rect.top + ((1 - at.y) / 2) * size.height };
    },
    [x, y] as const,
  );
}

/** The `touch` lines the firmware printed, as `[fingers, x, y]`. */
async function touches(page: Page): Promise<number[][]> {
  const text = (await page.locator('[data-testid="serial"]').textContent()) ?? "";
  return [...text.matchAll(/touch f=(\d+) x=(\d+) y=(\d+)/g)].map((m) => [Number(m[1]), Number(m[2]), Number(m[3])]);
}

/** Waits until the firmware has printed `count` touch lines. */
async function printed(page: Page, count: number): Promise<number[][]> {
  await expect.poll(async () => (await touches(page)).length, { timeout: 30_000 }).toBeGreaterThanOrEqual(count);
  return touches(page);
}

test.describe("touch", () => {
  let context: BrowserContext;
  let page: Page;
  let logs: string[] = [];
  let env: NodeJS.ProcessEnv = process.env;
  let session = { ok: false, url: null as string | null, error: null as unknown, runtime: "" };
  /** Every press and release the page sent, in order, and where each reply says it landed. */
  const sent: Sent[] = [];
  const landed = new Map<number, number>();

  const orbe = (...args: string[]): OrbeEnvelope => orbeJson(process.env.ORBE ?? "", args, env);
  const touchesSent = () => sent.filter((m) => m.cmd === "press" || m.cmd === "release");

  test.beforeAll(async ({ browser }) => {
    session = headedSession();
    env = { ...process.env, XDG_RUNTIME_DIR: session.runtime };
    delete env.ORBE_SESSION;
    delete env.ORBE_VIEWER_DIR;
    context = await browser.newContext({ viewport: VIEW });
    // Serial opens by itself on the first print and the board slides aside. Open from the start,
    // it leaves the glass where a test aims.
    await startCards(context, ["serial"]);
    page = await context.newPage();
    logs = collectLogs(page, "all");
    page.on("websocket", (socket) => {
      socket.on("framesent", ({ payload }) => {
        const message = JSON.parse(String(payload)) as Sent;
        if (message.cmd === "press" || message.cmd === "release") sent.push(message);
      });
      socket.on("framereceived", ({ payload }) => {
        const message = JSON.parse(String(payload)) as { type?: string; id?: number; reply?: { data?: { landed_ms?: number } } };
        const at = message.reply?.data?.landed_ms;
        if (message.type === "reply" && typeof message.id === "number" && typeof at === "number") landed.set(message.id, Math.round(at * 1e9));
      });
    });
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("the page opens the round panel, and the app is ready for touches after 600 ms", async () => {
    expect(session.ok, JSON.stringify(session.error)).toBe(true);
    await page.goto(session.url ?? "");
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@lcd")?.getObjectByName("glass") !== undefined, null, {
      timeout: 30_000,
    });
    await waitState(page, "paused");
    expect(orbe("step", "600ms").ok).toBe(true);
    await expect.poll(async () => (await page.locator('[data-testid="serial"]').textContent()) ?? "", { timeout: 30_000 }).toContain("poll f=0");
    await page.waitForTimeout(500);
    await shot(page, "touch-before");
    expect(await touches(page)).toEqual([]);
  });

  test("a tap on the glass sends one press at its pixel and one release, and the firmware reads that point", async () => {
    const at = await pixelAt(page, 180, 90);
    await page.mouse.move(at.x, at.y);
    await page.mouse.down();
    await page.mouse.up();
    await expect.poll(() => touchesSent().length).toBe(2);
    expect(touchesSent().map(({ cmd, ref, x, y }) => ({ cmd, ref, x, y }))).toEqual([
      { cmd: "press", ref: "@tp", x: 180, y: 90 },
      { cmd: "release", ref: "@tp", x: undefined, y: undefined },
    ]);
    expect(orbe("step", SETTLES).ok).toBe(true);
    expect(await printed(page, 2)).toEqual([
      [1, 180, 90],
      [0, 180, 90],
    ]);
    await shot(page, "touch-tap");
  });

  test("a press off the round glass is no touch", async () => {
    const from = touchesSent().length;
    // The panel's corner pixel lies outside its circle, on the bezel.
    const corner = await pixelAt(page, 4, 4);
    await page.mouse.move(corner.x, corner.y);
    await page.mouse.down();
    await page.mouse.up();
    await page.waitForTimeout(500);
    expect(touchesSent().slice(from)).toEqual([]);
  });

  test("a held finger stays down while time runs, and lifts when the button does", async () => {
    const from = touchesSent().length;
    const at = await pixelAt(page, 90, 270);
    await page.mouse.move(at.x, at.y);
    await page.mouse.down();
    await expect.poll(() => touchesSent().length).toBe(from + 1);
    expect(orbe("step", SETTLES).ok).toBe(true);
    expect((await printed(page, 3)).slice(2)).toEqual([[1, 90, 270]]);
    await page.mouse.up();
    await expect.poll(() => touchesSent().length).toBe(from + 2);
    expect(orbe("step", SETTLES).ok).toBe(true);
    expect((await printed(page, 4)).slice(2)).toEqual([
      [1, 90, 270],
      [0, 90, 270],
    ]);
  });

  test("a drag while playing reports at most once a report period, and the firmware reads each point", async () => {
    const from = touchesSent().length;
    const before = (await touches(page)).length;
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
    const start = await pixelAt(page, 100, 180);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    for (let k = 1; k <= 32; k += 1) {
      const to = await pixelAt(page, 100 + 5 * k, 180);
      await page.mouse.move(to.x, to.y);
      await page.waitForTimeout(16);
    }
    await page.mouse.up();
    await expect.poll(() => touchesSent().at(-1)?.cmd, { timeout: 10_000 }).toBe("release");
    await shot(page, "touch-drag");
    await page.waitForTimeout(500);
    await page.click('[data-testid="play"]');
    await waitState(page, "paused");
    expect(orbe("step", SETTLES).ok).toBe(true);

    const drag = touchesSent().slice(from);
    const presses = drag.slice(0, -1);
    expect(drag.at(-1)?.cmd).toBe("release");
    expect(presses.length).toBeGreaterThanOrEqual(2);
    expect(presses.every((m) => m.cmd === "press" && m.y === 180)).toBe(true);
    expect(presses[0]?.x).toBe(100);
    const xs = presses.map((m) => m.x ?? 0);
    expect(xs.every((x, k) => k === 0 || x > (xs[k - 1] ?? 0))).toBe(true);
    const times = drag.map((m) => landed.get(m.id) ?? Number.NaN);
    const gaps = times.slice(1, -1).map((t, k) => t - (times[k] ?? 0));
    expect(gaps.every((gap) => gap >= REPORT_PS), JSON.stringify(times)).toBe(true);
    const last = presses.at(-1);
    expect((await printed(page, before + drag.length)).slice(before)).toEqual([
      ...presses.map((m) => [1, m.x, m.y]),
      [0, last?.x, last?.y],
    ]);
    expect(logs.filter((line) => /error/i.test(line))).toEqual([]);
  });
});
