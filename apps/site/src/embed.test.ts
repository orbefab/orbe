import { expect, test } from "vitest";
import { embedLine } from "./embed";

test("the line is one plain iframe, and a title cannot end its attribute", () => {
  const line = embedLine("nano-oled", 'A 0.96" <OLED> & a Nano');
  expect(line).toMatch(/^<iframe src="https:\/\/orbefab\.com\/orbe\/blocks\/nano-oled\/embed\/" [^\n]*><\/iframe>$/);
  expect(line).toContain('title="A 0.96&quot; &lt;OLED> &amp; a Nano, a live circuit"');
});
