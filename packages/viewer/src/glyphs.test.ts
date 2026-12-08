import { expect, test } from "vitest";

declare global {
  interface ImportMeta {
    glob(pattern: readonly string[], options: { readonly query: "?raw"; readonly import: "default"; readonly eager: true }): Record<string, string>;
  }
}

// A character such as U+25C0 or U+25B6 can show as text or as a colour emoji, and on Linux the
// emoji font wins unless U+FE0E asks for text. The viewer draws such glyphs or asks for text.
test("no viewer source shows a character a font may draw as a colour emoji", () => {
  const sources = import.meta.glob(["./*.ts", "./*.tsx", "!./*.test.ts"], { query: "?raw", import: "default", eager: true });
  const found: string[] = [];
  for (const [name, text] of Object.entries(sources)) {
    for (const match of text.matchAll(/(?![\x00-\x7f])\p{Emoji}(?!︎)/gu)) {
      found.push(`${name}:${text.slice(0, match.index).split("\n").length} U+${match[0].codePointAt(0)?.toString(16).toUpperCase()}`);
    }
  }
  expect(Object.keys(sources)).toContain("./desk-view.tsx");
  expect(found).toEqual([]);
});
