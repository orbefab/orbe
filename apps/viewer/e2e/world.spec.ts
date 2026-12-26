import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import type { BrowserContext, Page } from "@playwright/test";
import { collectLogs, expect, headedSession, orbeJson, shot, startCards, test, waitState, type OrbeEnvelope } from "../../../e2e/support";

const VIEW = { width: 1280, height: 720 };
const ROW = '[data-testid="world-light"]';
const FIELD = '[data-testid="world-light-value"]';
const MORE = '[data-testid="world-light-inc"]';
/** The values the light's keys and buttons step through. */
const ROUND_LUX = [0, 1, 2, 3, 5, 10, 20, 30, 50, 100, 200, 300, 500, 1000, 2000, 3000, 5000, 10_000, 20_000, 30_000, 50_000, 100_000];

/** `10000 * (10 / light)` ohm, at most 1 Mohm. 0 lx is the dark rail. */
function ldrOhm(light: number): number {
  if (light === 0) return 1_000_000;
  return Math.min(1_000_000, 10_000 * (10 / light));
}

/** The divider's middle, 5 V over 10 kohm and the LDR. */
function mid(light: number): number {
  const ohm = ldrOhm(light);
  return (5 * ohm) / (10_000 + ohm);
}

function pinVoltage(envelope: OrbeEnvelope): number | undefined {
  const value = envelope.data?.value as { v?: number } | undefined;
  return value?.v;
}

/** A reading as the cards print it, such as `4.154 V` or `276.4 µA`, as a number. */
function shownValue(text: string | null): number {
  const match = /(-?[\d.]+) (p|n|µ|m)?[VAW]/.exec(text ?? "");
  if (match === null) return Number.NaN;
  const scale = { p: 1e-12, n: 1e-9, µ: 1e-6, m: 1e-3 }[match[2] as "p"] ?? 1;
  return Number(match[1]) * scale;
}

/** Whether `text`, printed to four digits, is `value`. */
function reads(text: string | null, value: number | undefined): boolean {
  return value !== undefined && Math.abs(shownValue(text) - value) <= 1e-3 * Math.abs(value);
}

/** Whether `found`, a reading `--json` gives, is `expected` to a part in a thousand. */
function near(found: number | undefined, expected: number): boolean {
  return found !== undefined && Math.abs(found - expected) <= 1e-3 * Math.abs(expected);
}

test.describe("light divider", () => {
  let context: BrowserContext;
  let page: Page;
  let logs: string[] = [];
  let env: NodeJS.ProcessEnv = process.env;
  let session = { ok: false, url: null as string | null, session: null as string | null, error: null as unknown, runtime: "" };
  /** The value of every `set` the page sent, in order. */
  const sets: (number | string)[] = [];

  const orbe = (...args: string[]): OrbeEnvelope => orbeJson(process.env.ORBE ?? "", args, env);

  /** The `set`s sent since `from`, once the frame shows `light` and nothing more was sent for a
   * while longer than the field waits after a key, and once the session's divider reads it. */
  async function landed(from: number, light: number) {
    await page.waitForFunction(
      ([field, light]) => document.querySelector(field)?.getAttribute("data-frame") === light,
      [FIELD, String(light)] as const,
      { timeout: 10_000 },
    );
    await page.waitForTimeout(800);
    // A session that has just started playing solves the divider on its next step.
    await expect.poll(() => near(pinVoltage(orbe("get", "@ldr.a")), mid(light)), { timeout: 10_000 }).toBe(true);
    const field = page.locator(FIELD);
    return {
      sent: sets.slice(from),
      frame: await field.getAttribute("data-frame"),
      field: await field.inputValue(),
      divider: near(pinVoltage(orbe("get", "@ldr.a")), mid(light)),
    };
  }

  const shown = (light: string) => ({ frame: light, field: light, divider: true });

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
        const message = JSON.parse(String(payload)) as { cmd?: string; value?: number | string };
        if (message.cmd === "set" && message.value !== undefined) sets.push(message.value);
      }),
    );
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("the page opens paused with the light at the scene's 300 lx in the Inputs card", async () => {
    expect(session.ok, JSON.stringify(session.error)).toBe(true);
    await page.goto(session.url ?? "");
    await page.waitForSelector(ROW, { timeout: 30_000 });
    await waitState(page, "paused");
    expect(await landed(0, 300)).toEqual({ sent: [], ...shown("300") });
    await shot(page, "world-opened");
  });

  test("`orbe set light 50` shows on the paused page, and the divider follows once it plays", async () => {
    const from = sets.length;
    const set = orbe("set", "light", "50");
    await page.waitForFunction((field) => document.querySelector(field)?.getAttribute("data-frame") === "50", FIELD, { timeout: 10_000 });
    const paused = await page.locator('[data-testid="state"]').textContent();
    await shot(page, "world-cli-set");
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
    expect({ ok: set.ok, paused, ...(await landed(from, 50)) }).toEqual({ ok: true, paused: "paused", sent: [], ...shown("50") });
  });

  test("five quick ArrowUp presses in the field send one set, five round values up, to 1000 lx", async () => {
    const from = sets.length;
    await page.locator(FIELD).focus();
    for (let k = 0; k < 5; k += 1) await page.keyboard.press("ArrowUp");
    expect(await landed(from, 1000)).toEqual({ sent: [1000], ...shown("1000") });
  });

  test("Home sends 0 lx once", async () => {
    const from = sets.length;
    await page.keyboard.press("Home");
    expect(await landed(from, 0)).toEqual({ sent: [0], ...shown("0") });
  });

  test("ArrowUp held for 15 repeats sends one set, fifteen round values up, to 3000 lx", async () => {
    const from = sets.length;
    for (let k = 0; k < 15; k += 1) {
      await page.keyboard.down("ArrowUp");
      await page.waitForTimeout(30);
    }
    await page.keyboard.up("ArrowUp");
    expect(await landed(from, 3000)).toEqual({ sent: [3000], ...shown("3000") });
  });

  test("End then four quick ArrowDown send one set, 10000 lx", async () => {
    const from = sets.length;
    await page.keyboard.press("End");
    for (let k = 0; k < 4; k += 1) await page.keyboard.press("ArrowDown");
    expect(await landed(from, 10_000)).toEqual({ sent: [10_000], ...shown("10000") });
  });

  test("the + button held walks round values up and sends one set, when it lets go, of the value it shows", async () => {
    const box = await page.locator(MORE).boundingBox();
    if (box === null) throw new Error("the light's + button has no box");
    const from = sets.length;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.waitForTimeout(900);
    const whileHeld = sets.length - from;
    await page.mouse.up();
    await expect.poll(() => sets.length).toBeGreaterThan(from);
    const sent = sets.slice(from);
    const value = typeof sent[0] === "number" ? sent[0] : Number.NaN;
    const after = await landed(from, value);
    expect({ whileHeld, high: ROUND_LUX.includes(value) && value > 10_000, ...after }).toEqual({ whileHeld: 0, high: true, sent: [value], ...shown(String(value)) });
  });

  test("typing 300 and Enter sends 300 lx once, and an out-of-range value shows the session's reply", async () => {
    const from = sets.length;
    const field = page.locator(FIELD);
    await field.click();
    await field.fill("200000");
    await field.press("Enter");
    const why = await page.locator('[data-testid="world-light-error"]').textContent();
    const cli = orbe("set", "light", "200000");
    await field.fill("300");
    await field.press("Enter");
    expect({ why, cli: cli.error?.message, ...(await landed(from, 300)) }).toEqual({
      why: "light is from 0 to 100000 lx, not 200000; usage: set <quantity> <value> | set <ref> <value> | set network.<path> <value> | set network.mqtt.publish <topic> <payload> | set network.mqtt.retain <topic> <payload>",
      cli: "light is from 0 to 100000 lx, not 200000; usage: set <quantity> <value> | set <ref> <value> | set network.<path> <value> | set network.mqtt.publish <topic> <payload> | set network.mqtt.retain <topic> <payload>",
      sent: ["200000", "300"],
      ...shown("300"),
    });
    await shot(page, "world-300");
  });

  test("typed text applies once on Enter, Tab and a click away, Escape drops it, and an empty or unchanged field sends nothing", async () => {
    const field = page.locator(FIELD);
    const tabbed = sets.length;
    await field.click();
    await field.fill("30");
    await field.press("Tab");
    expect(await landed(tabbed, 30)).toEqual({ sent: ["30"], ...shown("30") });
    await shot(page, "world-tab-30");

    const left = sets.length;
    await field.click();
    await field.fill("50");
    await page.locator('[data-testid="clock"]').click();
    expect(await landed(left, 50)).toEqual({ sent: ["50"], ...shown("50") });

    const entered = sets.length;
    await field.click();
    await field.fill("70");
    await field.press("Enter");
    await field.press("Tab");
    expect(await landed(entered, 70)).toEqual({ sent: ["70"], ...shown("70") });

    const dropped = sets.length;
    await field.click();
    await field.fill("20");
    await field.press("Escape");
    await field.press("Tab");
    await page.waitForTimeout(800);
    expect({ sent: sets.slice(dropped), field: await field.inputValue() }).toEqual({ sent: [], field: "70" });

    // Enter on a field left empty, or showing the frame's value again, sends nothing, as Tab does.
    const kept = sets.length;
    const error = page.locator('[data-testid="world-light-error"]');
    await field.click();
    await field.fill("");
    await field.press("Enter");
    await page.waitForTimeout(800);
    const empty = { field: await field.inputValue(), error: await error.count() };
    await field.fill("30");
    await field.fill("70");
    await field.press("Enter");
    await page.waitForTimeout(800);
    expect({ sent: sets.slice(kept), empty, same: { field: await field.inputValue(), error: await error.count() } }).toEqual({
      sent: [],
      empty: { field: "70", error: 0 },
      same: { field: "70", error: 0 },
    });
  });

  test("the page refused no set", async () => {
    const errors = await page.evaluate(() => document.querySelector('[data-testid="errors"]')?.textContent ?? "");
    expect({
      refused: errors.split("\n").filter((line) => line.startsWith("set ")),
      pageErrors: logs.filter((line) => line.startsWith("pageerror")),
    }).toEqual({ refused: [], pageErrors: [] });
  });

  test("`orbe open` of a changed scene while paused at t = 0 reads again, and a probe whose part is gone is dropped for good", async () => {
    // The divider at 10 lx, opened anew, so the session is paused at t = 0. The copy is another
    // scene, which would open in a session of its own, so `--session` names the page's.
    const folder = resolve(".scratch/world-reopen");
    mkdirSync(folder, { recursive: true });
    const from = resolve("packages/session/tests/light-divider");
    for (const part of ["ldr.jsonc", "resistor.jsonc", "source.jsonc"]) copyFileSync(resolve(from, part), resolve(folder, part));
    const scene = readFileSync(resolve(from, "scene.jsonc"), "utf8");
    const atLight = (light: number, top = "rt") => scene.replace('"light": 300', `"light": ${light}`).replaceAll('"rt"', `"${top}"`).replaceAll('"rt.', `"${top}.`);
    writeFileSync(resolve(folder, "scene.jsonc"), atLight(10));
    expect(orbe("open", "--session", session.session ?? "", resolve(folder, "scene.jsonc")).ok).toBe(true);
    // Once the page has the new scene, so its own save of the probes it keeps comes first.
    await page.waitForFunction((field) => document.querySelector(field)?.getAttribute("data-frame") === "10", FIELD, { timeout: 10_000 });
    // The Part card on @ldr, and probes on @ldr.a and on the top resistor.
    await page.evaluate(() => {
      window.localStorage.setItem("orbe-viewer-desk-cli", JSON.stringify({ cards: { part: "open", probes: "open" }, raised: ["probes", "part"], selected: "@ldr" }));
      window.localStorage.setItem("orbe-viewer-probes-cli", JSON.stringify([{ ref: "@ldr.a" }, { ref: "@rt" }]));
    });
    await page.reload();
    await waitState(page, "paused");
    const partV = page.locator('[data-card="part"] [data-testid="part-v"]');
    const probeA = page.locator('[data-probe="@ldr.a"] [data-testid="probe-value"]');
    const labelA = page.locator('[data-testid="probe-label"]', { hasText: "@ldr.a" });
    const dim = (orbe("get", "@ldr").data?.value as { v?: number } | undefined)?.v;
    await expect.poll(async () => reads(await partV.textContent(), dim), { timeout: 10_000 }).toBe(true);
    await expect.poll(async () => reads(await probeA.textContent(), dim), { timeout: 10_000 }).toBe(true);
    await expect(page.locator('[data-probe="@rt"]')).toHaveCount(1);

    // The same divider at 1000 lx, opened while paused at t = 0: no time moves and no probe changes.
    writeFileSync(resolve(folder, "scene.jsonc"), atLight(1000));
    expect(orbe("open", "--session", session.session ?? "", resolve(folder, "scene.jsonc")).ok).toBe(true);
    const bright = (orbe("get", "@ldr").data?.value as { v?: number } | undefined)?.v;
    expect({ t: await page.locator('[data-testid="time"]').textContent(), changed: Math.abs((bright ?? 0) - (dim ?? 0)) > 0.5 }).toEqual({ t: "t = 0.000000 s", changed: true });
    await expect.poll(async () => reads(await partV.textContent(), bright), { timeout: 10_000 }).toBe(true);
    await expect.poll(async () => reads(await probeA.textContent(), bright), { timeout: 10_000 }).toBe(true);
    await expect.poll(async () => reads(await labelA.textContent(), bright), { timeout: 10_000 }).toBe(true);

    // Then with its top resistor renamed: the probe on @rt goes, from the page and from storage.
    writeFileSync(resolve(folder, "scene.jsonc"), atLight(1000, "rtop"));
    expect(orbe("open", "--session", session.session ?? "", resolve(folder, "scene.jsonc")).ok).toBe(true);
    await expect(page.locator('[data-probe="@rt"]')).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => window.localStorage.getItem("orbe-viewer-probes-cli"))).toBe(JSON.stringify([{ ref: "@ldr.a" }]));
    await shot(page, "world-reopen-at-zero");
  });

  test("`orbe close` ends the session", async () => {
    const closed = orbe("close");
    await page.waitForSelector('[data-testid="closed"]', { timeout: 10_000 });
    expect(closed.ok).toBe(true);
  });
});
