import { INSTALL } from "@orbe/brand/message";
import type { Page } from "@playwright/test";
import { expect, registryIds, test } from "../../../e2e/support";

// The install-off build has no `orbe add` line, so the phone-width and Copy checks that depend
// on it run here, against the build `check-site.sh` makes with ORBE_SITE_INSTALL=1.
test.skip(process.env.ORBE_SITE_INSTALL_E2E !== "1", "runs against a build with install lines");

/** The commands a page shows, each as its Copy button copies it. */
const commands = (page: Page) => page.locator("main pre[data-copy-text]").allTextContents();

test("Docs shows the install line, and how to update and remove orbe", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/`);
  await expect(page.getByTestId("install")).toHaveCount(1);
  expect(await commands(page)).toEqual([
    INSTALL,
    "rm -f ~/.local/bin/orbe ~/.local/bin/THIRD_PARTY_LICENSES\nrm -rf ~/.cache/orbe ~/.config/orbe",
    "rm -f ~/.local/bin/orbe ~/.local/bin/THIRD_PARTY_LICENSES\nrm -rf ~/Library/Caches/orbe ~/Library/Application\\ Support/orbe",
    'export PATH="$HOME/.local/bin:$PATH"',
  ]);
  await expect(page.getByTestId("cli-coming")).toHaveCount(0);
  await expect(page.locator("#install")).toContainText("For Linux, or a Mac with Apple silicon.");
  await expect(page.locator("#update")).toContainText("To update, run the install line again.");
  await context.close();
});

test("a Block's page copies a message that starts from the Block and holds the visitor's own idea", async ({ browser, host }) => {
  const context = await browser.newContext();
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  const card = page.locator("form", { hasText: "Make it yours" });
  const copy = card.getByRole("button", { name: "Copy for my agent" });
  const message = (idea: string) =>
    `I want to build ${idea}.\nStart from the orbe Block nano-button-led.\nUse orbe to design and test it before I buy parts.\nIf orbe is not installed, run: ${INSTALL}\nThen run \`orbe skills get core\` and follow it.`;
  const copied = () => page.evaluate(() => navigator.clipboard.readText());
  await expect(card).toContainText("Start from the orbe Block nano-button-led.");
  await copy.click();
  await expect.poll(copied).toBe(message("a doorbell with a buzzer"));
  await card.getByRole("button", { name: "As it is" }).click();
  await copy.click();
  await expect.poll(copied).toMatch(/^I want to build .+\.\nStart from the orbe Block nano-button-led\./);
  expect(await copied()).not.toContain("doorbell");
  await card.getByLabel("I want to build").fill("a bell for my shop");
  await copy.click();
  await expect.poll(copied).toBe(message("a bell for my shop"));
  await context.close();
});

test("picking an idea or copying leaves the live view and the card as tall as they were", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const page = await context.newPage();
  // Its project needs one more line than "As it is".
  await page.goto(`${host.base}/orbe/blocks/nano-remote-lamp/`);
  const card = page.locator("form", { hasText: "Make it yours" });
  const heights = async () => [(await card.boundingBox())?.height, (await page.locator("[data-nojs-tall]").boundingBox())?.height];
  for (const width of [1280, 416]) {
    await page.setViewportSize({ width, height: 900 });
    const before = await heights();
    await card.getByRole("button", { name: "As it is" }).click();
    await expect(card.getByLabel("I want to build")).toHaveValue("this circuit, just as it is");
    expect(await heights()).toEqual(before);
    await card.getByRole("button", { name: "Copy for my agent" }).click();
    await expect(card.getByRole("status")).toHaveText("Copied. Now paste it into your agent.");
    expect(await heights()).toEqual(before);
    await card.getByRole("button", { name: "TV backlight" }).click();
  }
  await context.close();
});

test("with no script, a Block's page still shows the message to copy", async ({ browser, host }) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  await expect(page.getByText("Start from the orbe Block nano-button-led.")).toBeVisible();
  await expect(page.getByText(`If orbe is not installed, run: ${INSTALL}`)).toBeVisible();
  await context.close();
});

test("the part and the Block with the longest install line fit a phone width", async ({ browser, host }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const page = await context.newPage();
  const fits = () => page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1);
  const longest = (ids: string[]) => ids.reduce((a, b) => (b.length > a.length ? b : a));
  for (const path of [`/orbe/parts/${longest(registryIds("part"))}/`, `/orbe/blocks/${longest(registryIds("block"))}/`]) {
    await page.goto(`${host.base}${path}`);
    if (path.startsWith("/orbe/blocks/")) await page.locator("summary", { hasText: "Add it yourself" }).click();
    const install = page.locator('[data-testid="install"]');
    await expect(install, path).toBeVisible();
    const copy = install.locator('[data-testid="copy"]');
    await expect(copy, path).toBeVisible();
    const box = await copy.boundingBox();
    expect(box, path).not.toBeNull();
    expect(box!.x + box!.width, path).toBeLessThanOrEqual(391);
    expect(await fits(), path).toBe(true);
    if (path.startsWith("/orbe/blocks/")) {
      await page.locator('[data-testid="view-code"]').click();
      expect(await fits(), `${path} code`).toBe(true);
    }
  }
  await context.close();
});

async function refused(page: Page, host: string, script: string) {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.addInitScript(script);
  await page.goto(`${host}/orbe/parts/capacitor-electrolytic-radial/`);
  const install = page.locator('[data-testid="install"]');
  const command = await install.locator("[data-copy-text]").innerText();
  await install.locator('[data-testid="copy"]').click();
  const button = install.locator('[data-testid="copy"]');
  await expect(button).toHaveText("Couldn't copy");
  await expect(button).toHaveAttribute("data-copy-state", "failed");
  expect(await page.evaluate(() => window.getSelection()?.toString() ?? "")).toBe(command);
  expect(errors, JSON.stringify(errors)).toEqual([]);
}

test("Copy selects the command when the clipboard is missing", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await refused(page, host.base, "Object.defineProperty(navigator, 'clipboard', { configurable: true, get() { return undefined; } });");
  await context.close();
});

test("Copy selects the command when the write is refused", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await refused(
    page,
    host.base,
    "Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText() { return Promise.reject(new Error('denied')); } } });",
  );
  await context.close();
});

test("a Block's page has its orbe add line in a fold", async ({ browser, host }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
  const fold = page.locator("details", { hasText: "Add it yourself" });
  await expect(page.getByTestId("install")).toBeHidden();
  await fold.locator("summary").click();
  await expect(page.getByTestId("install")).toContainText("orbe add nano-button-led");
  await expect(fold.getByRole("link", { name: "Install it" })).toHaveAttribute("href", "/orbe/#install");
  await context.close();
});
