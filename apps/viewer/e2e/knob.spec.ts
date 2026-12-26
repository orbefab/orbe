import type { BrowserContext, Page } from "@playwright/test";
import { cameraOf, collectLogs, expect, headedSession, moved, orbeJson, shot, startCards, test, waitGlow, waitState, type OrbeEnvelope } from "../../../e2e/support";

const VIEW = { width: 1280, height: 720 };
const ROW = '[data-testid="param-pot1-position"]';
const FIELD = '[data-testid="param-pot1-position-value"]';

/** The turn of `@pot1`'s shaft from where the model draws it, in whole degrees clockwise seen from
 * the shaft, which is the joint's axis -Z. */
function knobDegrees(page: Page): Promise<number> {
  return page.evaluate(() => {
    const shaft = window.orbeViewer.get().scene.getObjectByName("@pot1")?.getObjectByName("shaft");
    if (shaft === undefined) throw new Error("no @pot1 shaft");
    const q = shaft.quaternion;
    return Math.round((2 * Math.atan2(-q.z, q.w) * 180) / Math.PI);
  });
}

function value(envelope: OrbeEnvelope): unknown {
  return envelope.data?.value;
}

test.describe("knob", () => {
  let context: BrowserContext;
  let page: Page;
  let logs: string[] = [];
  let env: NodeJS.ProcessEnv = process.env;
  let session = { ok: false, url: null as string | null, error: null as unknown, runtime: "" };
  /** Every `set` the page sent, in order. */
  const sets: { ref?: string; value?: number | string }[] = [];

  const orbe = (...args: string[]): OrbeEnvelope => orbeJson(process.env.ORBE ?? "", args, env);

  /** Waits for the frame to show `position`, then for the knob to stand at its angle. */
  async function shown(position: number) {
    await page.waitForFunction(
      ([field, position]) => document.querySelector(field)?.getAttribute("data-frame") === position,
      [FIELD, String(position)] as const,
      { timeout: 10_000 },
    );
    const degrees = Math.round((position - 0.5) * 300);
    await page.waitForFunction(
      (degrees) => {
        const q = window.orbeViewer.get().scene.getObjectByName("@pot1")?.getObjectByName("shaft")?.quaternion;
        return q !== undefined && Math.round((2 * Math.atan2(-q.z, q.w) * 180) / Math.PI) === degrees;
      },
      degrees,
      { timeout: 10_000 },
    );
    return { field: await page.locator(FIELD).inputValue(), knob: await knobDegrees(page) };
  }

  test.beforeAll(async ({ browser }) => {
    session = headedSession();
    env = { ...process.env, XDG_RUNTIME_DIR: session.runtime };
    delete env.ORBE_SESSION;
    delete env.ORBE_VIEWER_DIR;
    context = await browser.newContext({ viewport: VIEW });
    await startCards(context, ["inputs"]);
    page = await context.newPage();
    logs = collectLogs(page, "all");
    page.on("websocket", (socket) =>
      socket.on("framesent", ({ payload }) => {
        const message = JSON.parse(String(payload)) as { cmd?: string; ref?: string; value?: number | string };
        if (message.cmd === "set") sets.push({ ref: message.ref, value: message.value });
      }),
    );
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("the page opens paused with the Inputs card at the scene's position and the knob turned to it", async () => {
    expect(session.ok, JSON.stringify(session.error)).toBe(true);
    await page.goto(session.url ?? "");
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@pot1") !== undefined, null, { timeout: 30_000 });
    await page.waitForSelector(ROW, { timeout: 30_000 });
    await waitState(page, "paused");
    expect({ label: await page.locator('label[for="param-pot1-position-value"]').textContent(), ...(await shown(0.2)) }).toEqual({
      label: "pot1.position",
      field: "0.2",
      knob: -90,
    });
    await shot(page, "knob-opened");
  });

  test("typing 0.8 sends one set like `orbe set @pot1.position 0.8`, the knob turns and the LED lights", async () => {
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
    const from = sets.length;
    const field = page.locator(FIELD);
    await field.click();
    await field.fill("0.8");
    await field.press("Enter");
    const turned = await shown(0.8);
    await waitGlow(page, true);
    expect({ sent: sets.slice(from), ...turned, cli: value(orbe("get", "@pot1.position")) }).toEqual({
      sent: [{ ref: "@pot1.position", value: "0.8" }],
      field: "0.8",
      knob: 90,
      cli: 0.8,
    });
    await shot(page, "knob-turned");
  });

  test("`orbe pause` lists what the page's turn did while playing", async () => {
    const paused = orbe("pause", "--edges");
    const data = paused.data as
      | { edges?: { kind: string; refs?: string[]; level?: string }[]; leds?: { refs: string[]; state: string }[] }
      | undefined;
    await waitState(page, "paused");
    expect({
      ok: paused.ok,
      d13: (data?.edges ?? []).some((edge) => edge.refs?.[0] === "nano.D13" && edge.level === "high"),
      led1: data?.leds?.find((led) => led.refs[0] === "led1")?.state,
    }).toEqual({ ok: true, d13: true, led1: "lit" });
  });

  test("`orbe set @pot1.position 0.3` shows on the paused page, and the LED goes out once time runs", async () => {
    const from = sets.length;
    const set = orbe("set", "@pot1.position", "0.3");
    const turned = await shown(0.3);
    expect(orbe("step", "100ms").ok).toBe(true);
    await waitGlow(page, false);
    expect({ ok: set.ok, sent: sets.slice(from), ...turned }).toEqual({ ok: true, sent: [], field: "0.3", knob: -60 });
  });

  /** Where the page draws the middle of the knob's mark. */
  const knobTop = () =>
    page.evaluate(() => {
      const { scene, camera, size } = window.orbeViewer.get();
      const mark = scene.getObjectByName("mark:@pot1");
      const at = mark.position.clone().setFromMatrixPosition(mark.matrixWorld).project(camera);
      return { x: ((at.x + 1) / 2) * size.width, y: ((1 - at.y) / 2) * size.height };
    });

  test("dragging the knob on the board turns it, Inputs shows the value, and it stops at its end", async () => {
    const camera = await cameraOf(page);
    const from = sets.length;
    const top = await knobTop();
    await page.mouse.move(top.x + 4, top.y);
    await page.mouse.move(top.x, top.y);
    await expect(page.getByTestId("hover-label")).toHaveText("Turn pot1@pot1");
    await page.mouse.down();
    await page.mouse.move(top.x + 56, top.y, { steps: 8 });
    // 50 px past the click, at 1.5 degrees a px, are 75 of its 300 degrees.
    await expect(page.getByTestId("drag-value")).toHaveText("pot10.55");
    expect(await shown(0.55)).toEqual({ field: "0.55", knob: 15 });
    await page.mouse.move(top.x + 400, top.y, { steps: 8 });
    await page.mouse.up();
    expect(await shown(0.99)).toEqual({ field: "0.99", knob: 147 });
    expect(sets.slice(from).every(({ ref }) => ref === "@pot1.position")).toBe(true);
    expect(moved(camera, await cameraOf(page))).toBeLessThan(1e-6);
    await expect(page.getByTestId("hover-label")).toHaveCount(0);
    await shot(page, "knob-dragged");
  });

  test("`orbe set` in the middle of a drag shows beside the hand, whose next move sets its own value again", async () => {
    expect(orbe("set", "@pot1.position", "0.5").ok).toBe(true);
    await shown(0.5);
    const top = await knobTop();
    const label = page.getByTestId("drag-value");
    await page.mouse.move(top.x, top.y);
    await page.mouse.down();
    await page.mouse.move(top.x + 26, top.y, { steps: 4 });
    await expect(label).toHaveText("pot10.60");
    await shown(0.6);
    expect(orbe("set", "@pot1.position", "0.9").ok).toBe(true);
    await expect(label).toHaveText("pot10.90");
    // Less than one step on, so the hand asks for the value it asked for before.
    await page.mouse.move(top.x + 26.4, top.y);
    await expect(label).toHaveText("pot10.60");
    await shown(0.6);
    await page.mouse.up();
  });

  test("a camera glide that a hand on the knob stops goes on once the hand is gone, with nothing else to draw", async () => {
    const drawn = () => page.evaluate(() => window.orbeViewer.get().gl.info.render.frame as number);
    const top = await knobTop();
    await page.mouse.move(100, 120);
    await page.mouse.down();
    await page.mouse.move(103, 120);
    await page.mouse.move(125, 122);
    await page.mouse.up();
    await page.mouse.move(top.x, top.y);
    await page.mouse.down();
    // Under the hand the camera stands, and the page stops drawing.
    let last = -1;
    await expect.poll(async () => { const was = last; last = await drawn(); return last - was; }, { intervals: [500] }).toBe(0);
    const held = await cameraOf(page);
    // The window losing focus ends the drag, and changes nothing the page shows.
    await page.evaluate(() => window.dispatchEvent(new Event("blur")));
    await expect.poll(async () => moved(held, await cameraOf(page))).toBeGreaterThan(1);
    await page.mouse.up();
  });

  test("a position out of range goes to the session and shows its exact reply, as orbe set does", async () => {
    const from = sets.length;
    const field = page.locator(FIELD);
    await field.click();
    await field.fill("1.5");
    await field.press("Enter");
    const why = await page.locator('[data-testid="param-pot1-position-error"]').textContent();
    const cli = orbe("set", "@pot1.position", "1.5");
    await field.press("Escape");
    expect({ why, sent: sets.slice(from), code: cli.error?.code, message: cli.error?.message }).toEqual({
      why: "pot1.position is above 0 and below 1, not 1.5",
      sent: [{ ref: "@pot1.position", value: "1.5" }],
      code: "value",
      message: "pot1.position is above 0 and below 1, not 1.5",
    });
  });

  test("the page refused no set", async () => {
    const errors = await page.evaluate(() => document.querySelector('[data-testid="errors"]')?.textContent ?? "");
    expect({
      refused: errors.split("\n").filter((line) => line.startsWith("set ")),
      pageErrors: logs.filter((line) => line.startsWith("pageerror")),
    }).toEqual({ refused: [], pageErrors: [] });
  });

  test("`orbe close` ends the session", async () => {
    const closed = orbe("close");
    await page.waitForSelector('[data-testid="closed"]', { timeout: 10_000 });
    expect(closed.ok).toBe(true);
  });
});
