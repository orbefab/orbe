import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { LISTS, PROMISE, TELL_AGENT } from "./promise.ts";

const readme = readFileSync(new URL("../../../README.md", import.meta.url), "utf8");

describe("README.md says what the site says", () => {
  it("holds the promise word for word", () => {
    expect(readme).toContain(`\n${PROMISE}\n`);
  });
  it("holds the three lists, each item in its place", () => {
    for (const { title, items } of LISTS) {
      expect(readme).toContain(`### ${title}\n\n${items.map((item) => `- ${item}\n`).join("")}\n`);
    }
  });
  it("holds the line to paste to an agent", () => {
    expect(readme).toContain(`\n${TELL_AGENT}\n`);
  });
});
