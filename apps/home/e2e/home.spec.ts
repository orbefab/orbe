import { createHash } from "node:crypto";
import { expect, type Page, test } from "@playwright/test";

const message = (idea: string) => `I want to build ${idea}.
Use orbe to design and test it before I buy parts.
If orbe is not installed, run: curl -fsSL https://orbefab.com/orbe/install.sh | sh
Then run \`orbe skills get core\` and follow it.`;

const copied = (page: Page) => page.evaluate(() => navigator.clipboard.readText());
const background = (page: Page) => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
const LIGHT = "rgb(244, 244, 241)";
const DARK = "rgb(17, 18, 22)";

test("the button copies the message, with the idea, the words or the sentence a visitor puts in it", async ({ context, page }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto("/");
  const copy = page.getByRole("button", { name: "Copy for my agent" });
  const box = page.getByLabel("I want to build");

  await copy.click();
  await expect(page.getByRole("status")).toHaveText("Copied. Now paste it into your agent.");
  expect(await copied(page)).toBe(message("a controller that keeps my filament dry"));

  await page.getByRole("button", { exact: true, name: "Snake" }).click();
  await expect(page.getByRole("status")).toBeEmpty();
  await copy.click();
  expect(await copied(page)).toBe(message("a Snake game that fits in my pocket"));

  await box.fill("I want to build a clock\nfor the kitchen. ");
  await copy.click();
  expect(await copied(page)).toBe(message("a clock for the kitchen"));
});

test("a browser that refuses to copy gets the message selected", async ({ page }) => {
  await page.addInitScript(() => {
    navigator.clipboard.writeText = () => Promise.reject(new Error("refused"));
  });
  await page.goto("/");
  await page.getByRole("button", { name: "Copy for my agent" }).click();
  await expect(page.getByRole("status")).toContainText("The message is selected.");
  expect(await page.evaluate(() => String(getSelection()))).toBe(message("a controller that keeps my filament dry"));
});

test("/ answers in Markdown when a request prefers it, and in HTML otherwise", async ({ request }) => {
  const get = (accept: string) => request.get("/", { headers: { accept } });
  for (const accept of ["text/markdown", "text/markdown, text/html;q=0.9", "text/markdown, */*"]) {
    const answer = await get(accept);
    expect(answer.headers()["content-type"], accept).toBe("text/markdown; charset=utf-8");
    expect(answer.headers().vary).toContain("Accept");
    expect(await answer.text()).toContain(message("a controller that keeps my filament dry"));
  }
  for (const accept of ["*/*", "text/html,application/xhtml+xml,*/*;q=0.8", "text/html, text/markdown;q=0.5"]) {
    const answer = await get(accept);
    expect(answer.headers()["content-type"], accept).toContain("text/html");
    expect(answer.headers().vary).toContain("Accept");
    expect(answer.headers().link).toContain('</llms.txt>; rel="describedby"');
  }
});

test("addresses that moved lead on", async ({ request }) => {
  const brand = "https://github.com/orbefab/orbe/tree/main/packages/brand";
  const moved = { "/docs": "/orbe/", "/docs/": "/orbe/", "/docs/a/b.md": "/orbe/", "/brand": brand, "/brand/": brand };
  for (const [path, to] of Object.entries(moved)) {
    const answer = await request.get(path, { maxRedirects: 0 });
    expect([answer.status(), answer.headers().location], path).toEqual([302, to]);
  }
});

test("a wrong address answers 404 with a page that leads on", async ({ page, request }) => {
  for (const path of ["/docsy", "/brand/x", "/llms-full.txt"]) {
    expect((await request.get(path)).status(), path).toBe(404);
  }
  const answer = await page.goto("/no-such-page");
  expect(answer?.status()).toBe(404);
  await expect(page).toHaveTitle("Page not found | Orbefab");
  const main = page.getByRole("main");
  await expect(main.getByRole("heading", { name: "Page not found" })).toBeVisible();
  for (const [name, href] of [["Blocks", "/orbe/blocks/"], ["Parts", "/orbe/parts/"], ["Docs", "/orbe/"]] as const) {
    await expect(main.getByRole("link", { name })).toHaveAttribute("href", href);
  }
});

test("the theme follows the system until a visitor picks one, and then keeps it", async ({ page }) => {
  const painted = () => page.evaluate(() => document.querySelector<HTMLMetaElement>('meta[name="theme-color"]:not([media])')?.content);
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  expect(await background(page)).toBe(DARK);
  await page.emulateMedia({ colorScheme: "light" });
  expect(await background(page)).toBe(LIGHT);
  expect(await painted()).toBeUndefined();

  const other = await page.context().newPage();
  await other.emulateMedia({ colorScheme: "light" });
  await other.goto("/");
  const toggle = page.getByRole("button", { name: "Switch between light and dark" });
  await toggle.click();
  expect(await background(page)).toBe(DARK);
  await expect.poll(() => background(other)).toBe(DARK);
  await page.reload();
  expect(await background(page)).toBe(DARK);
  expect(await painted()).toBe("#111216");

  await toggle.click();
  await page.emulateMedia({ colorScheme: "dark" });
  await page.reload();
  expect(await background(page)).toBe(LIGHT);
});

test("the page works with no JavaScript", async ({ browser, baseURL }) => {
  const context = await browser.newContext({ baseURL, colorScheme: "dark", javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto("/");
  // page.evaluate still runs in a page whose own scripts are off.
  expect(await background(page)).toBe(DARK);
  await expect(page.getByRole("button", { name: "Switch between light and dark" })).toBeHidden();
  await expect(page.getByRole("button", { name: "Copy for my agent" })).toBeHidden();
  await expect(page.locator("form p").first()).toHaveText(message("a controller that keeps my filament dry"));
  for (const name of ["a robot’s eye.", "a pocket Snake.", "a thermostat.", "a filament dry box."]) {
    await expect(page.getByRole("heading", { name: `I want ${name}` })).toBeVisible();
  }
  await context.close();
});

test("each project leads to its Block", async ({ page }) => {
  await page.goto("/");
  // The theremin at the top is a recording, with no Block to open.
  await expect(page.locator("a[href*='theremin']")).toHaveCount(0);
  for (const [name, block] of [
    ["Robot’s eye", "knob-eye"],
    ["Pocket Snake", "devkitc-snake"],
    ["Thermostat", "knob-thermostat"],
    ["Filament dry box", "devkitc-dry-box"],
  ]) {
    await page.locator("#play").getByRole("button", { name }).click();
    const play = page.locator("[data-project]", { hasText: name }).getByRole("link", { name: "Play with it" });
    await expect(play).toBeVisible();
    await expect(play).toHaveAttribute("href", `/orbe/blocks/${block}/`);
  }
});

test("every file loads, nothing is logged, and a phone does not scroll sideways", async ({ page, baseURL }) => {
  const wrong: string[] = [];
  page.on("console", (line) => ["error", "warning"].includes(line.type()) && wrong.push(line.text()));
  page.on("pageerror", (error) => wrong.push(String(error)));
  page.on("response", (answer) => answer.status() >= 400 && wrong.push(`${answer.status()} ${answer.url()}`));
  page.on("request", (request) => {
    if (!request.url().startsWith(`${baseURL}/`) && !request.url().startsWith("data:")) wrong.push(request.url());
  });
  await page.setViewportSize({ width: 320, height: 700 });
  await page.goto("/");
  for (const name of ["Blocks", "Parts", "Docs", "GitHub"]) {
    await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name })).toBeInViewport({ ratio: 1 });
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
  // Lazy pictures load as the page passes.
  for (let seen = 0; seen < (await page.evaluate(() => document.documentElement.scrollHeight)); seen += 600) {
    await page.evaluate((top) => scrollTo(0, top), seen);
    await page.waitForTimeout(100);
  }
  await page.waitForLoadState("networkidle");
  expect(wrong).toEqual([]);
});

test("the index of skills names the skill the page serves", async ({ request }) => {
  const { skills } = await (await request.get("/.well-known/agent-skills/index.json")).json();
  expect(skills).toHaveLength(1);
  const file = await (await request.get(skills[0].url)).body();
  expect(skills[0].digest).toBe(`sha256:${createHash("sha256").update(file).digest("hex")}`);
});
