import type { Page } from "@playwright/test";
import { expect, openCard, shot, test, waitState } from "../../../e2e/support";

test.describe("serial output", () => {
  test("the comparator shows dark at 10 lx and light at 300 lx", async ({ page, host }) => {
    const shotName = host.name.replaceAll(" ", "-");
    await page.goto(`${host.base}/orbe/blocks/nano-light-comparator/`);
    await waitState(page, "playing");
    // The site's stage starts with every card closed.
    await openCard(page, "serial");
    const strip = page.locator('[data-testid="serial"]');
    await expect(strip).toContainText("light", { timeout: 30_000 });
    await expect(strip).not.toContainText("dark");
    await shot(page, `${shotName}-serial-300-light`);

    await setLight(page, "10");
    await expect(page.locator('[data-testid="world-light-value"]')).toHaveAttribute("data-frame", "10", { timeout: 15_000 });
    // The Block page's window holds one side's cards at a time, so Inputs folded Serial.
    await openCard(page, "serial");
    await expect(strip).toContainText("dark", { timeout: 30_000 });
    await shot(page, `${shotName}-serial-10-dark`);

    const dark = await strip.innerText();
    await setLight(page, "300");
    await expect(page.locator('[data-testid="world-light-value"]')).toHaveAttribute("data-frame", "300", { timeout: 15_000 });
    await openCard(page, "serial");
    await expect.poll(async () => strip.innerText(), { timeout: 30_000 }).toMatch(/dark[\s\S]*light/);
    expect(await strip.innerText()).not.toBe(dark);
    await shot(page, `${shotName}-serial-300-again`);
  });

  test("a reload shows the new session's text", async ({ page, host }) => {
    await page.goto(`${host.base}/orbe/blocks/nano-light-comparator/`);
    await waitState(page, "playing");
    await setLight(page, "10");
    await openCard(page, "serial");
    await expect(page.locator('[data-testid="serial"]')).toContainText("dark", { timeout: 30_000 });
    await page.reload();
    await waitState(page, "playing");
    // The site's stage starts with every card closed.
    await openCard(page, "serial");
    const strip = page.locator('[data-testid="serial"]');
    await expect(strip).toContainText("light", { timeout: 30_000 });
    await expect(strip).not.toContainText("dark");
    await shot(page, `${host.name.replaceAll(" ", "-")}-serial-reloaded`);
  });

  test("a Block that prints nothing counts no unread serial, and its card says so", async ({ page, host }) => {
    await page.goto(`${host.base}/orbe/blocks/nano-button-led/`);
    await waitState(page, "playing");
    await page.waitForFunction(
      () => {
        const time = document.querySelector('[data-testid="time"]')?.textContent ?? "";
        return time !== "" && time !== "t = 0.000000 s";
      },
      null,
      { timeout: 30_000 },
    );
    await expect(page.locator('[data-testid="chip-serial"] [data-testid="badge"]')).toHaveCount(0);
    await openCard(page, "serial");
    await expect(page.locator('[data-testid="serial"]')).toHaveText("No serial output yet.");
    await shot(page, `${host.name.replaceAll(" ", "-")}-serial-silent`);
  });

  test("at 375 by 812, the Serial card its chip opens is in view whole, beside the chip", async ({ page, host }) => {
    await page.setViewportSize({ width: 375, height: 812 });
    await page.goto(`${host.base}/orbe/blocks/nano-light-comparator/`);
    await waitState(page, "playing");
    // The site's stage starts with every card closed, so the chip is what a person reaches for.
    await openCard(page, "serial");
    const strip = page.locator('[data-testid="serial"]');
    await expect(strip).toContainText("light", { timeout: 30_000 });
    const chip = await page.locator('[data-testid="chip-serial"]').boundingBox();
    expect(chip !== null && chip.y >= 0 && chip.y + chip.height <= 812, `the chip at ${JSON.stringify(chip)}`).toBe(true);
    const box = await strip.boundingBox();
    expect(box, "the strip has a box").not.toBeNull();
    if (box === null) return;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.y).toBeGreaterThanOrEqual(0);
    expect(box.height).toBeGreaterThan(0);
    expect(box.x + box.width).toBeLessThanOrEqual(375 + 1);
    expect(box.y + box.height).toBeLessThanOrEqual(812);
    await shot(page, `${host.name.replaceAll(" ", "-")}-serial-375`);
  });

  test("the strip stays on a phone-width screen", async ({ page, host }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${host.base}/orbe/blocks/nano-light-comparator/`);
    await waitState(page, "playing");
    // The site's stage starts with every card closed.
    await openCard(page, "serial");
    const strip = page.locator('[data-testid="serial"]');
    await expect(strip).toContainText("light", { timeout: 30_000 });
    await strip.scrollIntoViewIfNeeded();
    const box = await strip.boundingBox();
    const viewport = page.viewportSize();
    expect(box, "the strip has a box").not.toBeNull();
    expect(viewport, "the viewport is set").not.toBeNull();
    if (box === null || viewport === null) return;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.y).toBeGreaterThanOrEqual(0);
    expect(box.height).toBeGreaterThan(0);
    expect(box.x + box.width).toBeLessThanOrEqual(viewport.width + 1);
    await shot(page, `${host.name.replaceAll(" ", "-")}-serial-phone`);
  });

  test("the strip is light on dark in both themes, as the circuit is", async ({ page, host }) => {
    const shotName = host.name.replaceAll(" ", "-");
    await page.goto(`${host.base}/orbe/blocks/nano-light-comparator/`);
    await waitState(page, "playing");
    // The site's stage starts with every card closed.
    await openCard(page, "serial");
    const strip = page.locator('[data-testid="serial"]');
    await expect(strip).toContainText("light", { timeout: 30_000 });
    for (const theme of ["light", "dark"]) {
      await page.evaluate((theme) => {
        document.documentElement.classList.remove("light", "dark");
        document.documentElement.classList.add(theme);
      }, theme);
      const { color, background } = await ink(strip);
      expect(luma(color), theme).toBeGreaterThan(luma(background));
      await shot(page, `${shotName}-serial-theme-${theme}`);
    }
  });
});

async function setLight(page: Page, value: string) {
  await openCard(page, "inputs");
  const field = page.locator('[data-testid="world-light-value"]');
  await field.click();
  await field.fill(value);
  await field.press("Enter");
}

function ink(strip: ReturnType<Page["locator"]>) {
  return strip.evaluate((element) => {
    // The text sits on its card's panel.
    const card = element.closest("[data-card]") ?? element;
    return { color: getComputedStyle(element).color, background: getComputedStyle(card).backgroundColor };
  });
}

function luma(rgb: string): number {
  const [red, green, blue] = rgb.match(/\d+/g)?.slice(0, 3).map(Number) ?? [0, 0, 0];
  return 0.2126 * (red ?? 0) + 0.7152 * (green ?? 0) + 0.0722 * (blue ?? 0);
}
