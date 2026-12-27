// Plays the trial in a headless browser and stops at the first thing that is wrong. The circuit itself
// is asked through the `orbe` program, not through the view. Pictures go to .scratch/mcp-play/pictures.
//
//   scripts/queue.sh --browser node apps/mcp-app/trial/play.ts [--only <part of a name>] [--gpu]
//   scripts/queue.sh --quiet node apps/mcp-app/trial/play.ts --measure
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import type { Browser, FrameLocator, Page, ViewportSize } from "@playwright/test";
import { Orbe } from "../server/orbe.ts";

const REPO = resolve(import.meta.dirname, "../../..");
const { chromium } = createRequire(join(REPO, "package.json"))("@playwright/test") as typeof import("@playwright/test");
const { values } = parseArgs({ options: { only: { type: "string", default: "" }, measure: { type: "boolean", default: false }, gpu: { type: "boolean", default: false }, orbe: { type: "string", default: join(homedir(), ".cache/orbe-release-1.1.0/bin/orbe") } } });

/** Drawn in software unless `--gpu`, which a busy computer needs. */
const DRAWN = values.gpu ? ["--use-angle=gl-egl", "--ignore-gpu-blocklist"] : ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"];
const SESSION = "mcp-play";
const PORT = 4458;
const OUT = join(REPO, ".scratch", SESSION, "pictures");
const orbe = new Orbe({ bin: values.orbe, session: SESSION, projects: [join(REPO, ".scratch", SESSION, "projects")] });
const DESK = { width: 1280, height: 860 };

const reads = (circuit: string) => orbe.snapshot(orbe.circuit(circuit));
async function until(what: string, holds: () => Promise<boolean>, ms = 30_000): Promise<void> {
  const end = Date.now() + ms;
  while (!(await holds().catch(() => false))) {
    if (Date.now() > end) throw new Error(`waited ${ms} ms for this: ${what}`);
    await new Promise((done) => setTimeout(done, 100));
  }
}
const led = (circuit: string, name: string, says: string) => until(`${name} is ${says}`, async () => new RegExp(`^\\s*${name} .*\\b${says}\\b`, "m").test(await reads(circuit)));

interface Chat {
  readonly page: Page;
  readonly view: FrameLocator;
  say(line: string): Promise<void>;
  picture(name: string): Promise<void>;
}

/** A chat with the circuit's view open and drawn. */
async function chat(browser: Browser, query: string, faults: string[], viewport: ViewportSize = DESK, touch = false): Promise<Chat> {
  const page = await browser.newPage({ viewport, hasTouch: touch, isMobile: touch });
  page.setDefaultTimeout(60_000);
  page.on("pageerror", (error) => faults.push(error.message));
  page.on("console", (message) => {
    if (message.type() === "error") faults.push(message.text());
  });
  await page.goto(`http://127.0.0.1:${PORT}/?${query}`);
  const view = page.getByTestId("view").locator("iframe").contentFrame().locator("iframe").contentFrame();
  const open: Chat = {
    page,
    view,
    async say(line) {
      const before = await page.getByTestId("says").count();
      await page.getByTestId(`say-${line}`).click();
      await until(`the chat answered ${line}`, async () => (await page.getByTestId("says").count()) > before && !(await page.locator("[data-testid^=say-]:disabled").count()));
    },
    async picture(name) {
      await page.waitForTimeout(700);
      await page.screenshot({ path: join(OUT, `${name}.png`) });
    },
  };
  await open.say("show");
  await view.getByTestId("viewer").waitFor();
  await view.getByTestId("loading").waitFor({ state: "detached" });
  await until("the view runs", async () => ((await page.getByTestId("pace").textContent()) ?? "").includes("pictures a second"));
  return open;
}

/** Holds a button of the bar, checks the LED while it is down, and lets go. */
async function hold({ page, view, picture }: Chat, circuit: string, name = "led1", shot?: string): Promise<void> {
  await led(circuit, name, "off");
  await view.getByTestId("hold-to-press").hover();
  await page.mouse.down();
  await led(circuit, name, "lit");
  if (shot !== undefined) await picture(shot);
  await page.mouse.up();
  await led(circuit, name, "off");
}
const time = async ({ view }: Chat) => (await view.getByTestId("clock").textContent()) ?? "";
async function moves(open: Chat): Promise<void> {
  const was = await time(open);
  await until("the circuit's clock moves in the view", async () => (await time(open)) !== was);
}

const PLAYS: Readonly<Record<string, (browser: Browser, faults: string[]) => Promise<void>>> = {
  async "button at every size, and a changed scene"(browser, faults) {
    const open = await chat(browser, "theme=light&circuit=button-led", faults);
    const { page, view } = open;
    await moves(open);
    await hold(open, "button-led");
    await open.picture("card-light");
    await open.say("change");
    await until("the new LED is in the circuit", async () => /led2 +led-5mm-blue/.test(await reads("button-led")));
    await hold(open, "button-led", "led2");
    await view.getByTestId("full").click();
    await page.locator("[data-testid=view][data-place=side]").waitFor();
    await hold(open, "button-led");
    await open.picture("side-light");
    await page.getByRole("button", { name: "Fill the window" }).click();
    await page.locator("[data-testid=view][data-place=full]").waitFor();
    await hold(open, "button-led");
    await open.picture("full-light");
    await page.getByTestId("view").getByRole("button", { name: "Dark" }).click();
    await until("the view turned dark", async () => (await view.getByTestId("viewer").getAttribute("data-theme")) === "dark");
    await open.picture("full-dark");
    await page.getByRole("button", { name: "Beside the chat" }).click();
    await open.picture("side-dark");
    await page.getByRole("button", { name: "Back to the chat" }).click();
    await hold(open, "button-led");
    await open.picture("card-dark");
  },
  async "a sensor and a knob in the inputs, and the selected part"(browser, faults) {
    const open = await chat(browser, "theme=dark&circuit=night-light", faults);
    const { page, view } = open;
    await led("night-light", "led1", "off");
    await view.getByTestId("chip-inputs").click();
    const light = view.getByRole("slider").first();
    await light.focus();
    await light.press("Home");
    await led("night-light", "led1", "lit");
    await open.picture("sensor-dark");
    await light.press("End");
    await led("night-light", "led1", "off");
    await view.getByTestId("chip-inputs").click();
    await view.locator("canvas").first().click({ position: { x: 380, y: 200 } });
    await page.getByTestId("selected").waitFor();
    assert.match((await page.getByTestId("selected").textContent()) ?? "", /@[\w.]+ \([a-z0-9-]+\)/);
    await open.say("this");
    await open.picture("selected-dark");
  },
  async "a rotary knob with a screen, in an app that passes everything on"(browser, faults) {
    const open = await chat(browser, "theme=light&circuit=knob-dial&rules=through-app", faults);
    await moves(open);
    await open.view.getByTestId("full").click();
    await until("the board waits at 0", async () => /value=0/.test((await open.view.getByTestId("serial").textContent()) ?? ""));
    // The camera takes its place first.
    await open.page.waitForTimeout(1500);
    const box = await open.view.locator("canvas").first().boundingBox();
    assert(box !== null);
    // A quarter turn clockwise along the ring, from its right side to its front, where the camera shows it.
    const ring = (turn: number) => [box.x + box.width * (0.493 + 0.247 * Math.cos(turn)), box.y + box.height * (0.296 + 0.122 * Math.sin(turn))] as const;
    await open.page.mouse.move(...ring(0));
    await open.page.mouse.down();
    for (let k = 1; k <= 12; k += 1) await open.page.mouse.move(...ring((k / 12) * (Math.PI / 2)));
    await open.page.mouse.up();
    await until("the board counts the turn", async () => /value=-?[1-9]/.test((await open.view.getByTestId("serial").textContent()) ?? ""));
    await open.picture("knob-side");
  },
  async "an app that passes everything on"(browser, faults) {
    const open = await chat(browser, "theme=light&circuit=button-led&rules=through-app", faults);
    await moves(open);
    await hold(open, "button-led");
    await open.say("change");
    await open.page.getByTestId("card").scrollIntoViewIfNeeded();
    await hold(open, "button-led", "led2", "held");
  },
  async "an app that passes one call at a time, 50 ms late"(browser, faults) {
    const open = await chat(browser, "theme=light&circuit=button-led&rules=through-app&lag=50&in-turn", faults);
    await moves(open);
    // Calls 50 ms apart carry 20 pictures a second at most, so more would mean the delay is not there.
    const rate = Number(/^\d+/.exec((await open.page.getByTestId("pace").textContent()) ?? "")?.[0]);
    assert(rate > 0 && rate <= 21, `${rate} pictures a second`);
    await hold(open, "button-led");
  },
  async "a frame with no origin that may reach this computer"(browser, faults) {
    const open = await chat(browser, "theme=dark&circuit=button-led&rules=strict", faults);
    await moves(open);
    await hold(open, "button-led");
  },
  async "an app that does not say what a view may reach"(browser, faults) {
    const open = await chat(browser, "theme=dark&circuit=button-led&silent", faults);
    await hold(open, "button-led");
  },
  async "a phone's width"(browser, faults) {
    const open = await chat(browser, "theme=light&circuit=button-led", faults, { width: 390, height: 780 }, true);
    await moves(open);
    await open.picture("phone-card");
    await open.view.getByTestId("full").click();
    await open.page.locator("[data-testid=view][data-place=full]").waitFor();
    await open.picture("phone-full");
  },
  async "a circuit that stops and comes back"(browser, faults) {
    const open = await chat(browser, "theme=light&circuit=button-led", faults);
    await orbe.close(orbe.circuit("button-led"));
    await open.view.getByRole("button", { name: "Start it again" }).waitFor();
    await open.picture("stopped");
    await open.view.getByRole("button", { name: "Start it again" }).click();
    await hold(open, "button-led");
    await orbe.close(orbe.circuit("button-led"));
    await open.view.getByRole("button", { name: "Start it again" }).waitFor();
    await orbe.open(orbe.circuit("button-led"));
    await open.view.getByRole("button", { name: "Start it again" }).waitFor({ state: "detached" });
    await hold(open, "button-led");
  },
};

/** What each road carries: pictures a second, and ms from a press to the first picture after it. The
 * view counts both itself. */
const ROADS = {
  "straight": "rules=may-reach",
  "through the app": "rules=through-app",
  "through the app, 20 ms late": "rules=through-app&lag=20",
  "through the app, 50 ms late": "rules=through-app&lag=50",
  "through the app, 50 ms late, one at a time": "rules=through-app&lag=50&in-turn",
} as const;
async function measure(browser: Browser, circuit: string, query: string): Promise<string> {
  const { page, view } = await chat(browser, `circuit=${circuit}&${query}`, []);
  const said = async () => /^(\d+) pictures a second(?:, (\d+) ms)?/.exec((await page.getByTestId("pace").textContent()) ?? "");
  const rates: number[] = [];
  const waits: number[] = [];
  if (circuit === "button-led") await view.getByTestId("hold-to-press").hover();
  for (let k = 0; k < 6; k += 1) {
    if (circuit === "button-led") await (k % 2 === 0 ? page.mouse.down() : page.mouse.up());
    // The view reports once a second.
    await page.waitForTimeout(1150);
    const now = await said();
    rates.push(Number(now?.[1] ?? 0));
    if (now?.[2] !== undefined) waits.push(Number(now[2]));
  }
  await page.close();
  const middle = (list: number[]) => list.sort((a, b) => a - b)[Math.floor(list.length / 2)];
  return `${middle(rates)} pictures a second${waits.length === 0 ? "" : `, press to picture ${middle(waits)} ms (${Math.min(...waits)} to ${Math.max(...waits)}, ${waits.length} presses)`}`;
}

mkdirSync(OUT, { recursive: true });
const server = spawn(process.execPath, [join(import.meta.dirname, "main.ts"), "--port", String(PORT), "--session", SESSION, "--orbe", values.orbe], { stdio: ["ignore", "pipe", "inherit"] });
let failed = false;
async function run(name: string, play: (typeof PLAYS)[string]): Promise<void> {
  const browser = await chromium.launch({ args: DRAWN });
  const faults: string[] = [];
  const start = Date.now();
  try {
    await play(browser, faults);
    assert.deepEqual(faults, [], "the pages reported errors");
    console.log(`ok    ${name} (${((Date.now() - start) / 1000).toFixed(1)} s)`);
  } catch (error) {
    failed = true;
    console.log(`WRONG ${name}\n${error instanceof Error ? error.message : String(error)}\n${faults.join("\n")}`);
    for (const page of browser.contexts().flatMap((each) => each.pages())) await page.screenshot({ path: join(OUT, `wrong ${name}.png`) }).catch(() => {});
  }
  await browser.close();
}
try {
  await new Promise<void>((done, fail) => {
    server.stdout.once("data", () => done());
    server.once("exit", (code) => fail(new Error(`the trial ended with ${code}`)));
  });
  if (values.measure) {
    const browser = await chromium.launch({ args: DRAWN });
    for (const [name, query] of Object.entries(ROADS)) console.log(`button-led, ${name}: ${await measure(browser, "button-led", query)}`);
    for (const name of ["straight", "through the app", "through the app, 50 ms late"] as const) console.log(`knob-dial, ${name}: ${await measure(browser, "knob-dial", ROADS[name])}`);
    await browser.close();
  }
  const wanted = Object.entries(values.measure ? {} : PLAYS).filter(([name]) => name.includes(values.only));
  // One at a time: the browser draws in software and fills the computer by itself.
  for (const [name, play] of wanted) await run(name, play);
} finally {
  server.kill("SIGTERM");
  if (server.exitCode === null) await new Promise((done) => server.once("exit", done));
}
process.exit(failed ? 1 : 0);
