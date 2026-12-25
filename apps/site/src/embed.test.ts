import { expect, test } from "vitest";
import { embedLine } from "./embed";

test("the line is one plain iframe, on orbefab.com, with the choices in it", () => {
  const line = embedLine("nano-button-led", "Button and LED", { height: 420, now: false });
  expect(line).toMatch(/^<iframe [^<>]*><\/iframe>$/);
  expect(line).toContain('src="https://orbefab.com/orbe/blocks/nano-button-led/embed/"');
  expect(line).toContain('height="420"');
  expect(embedLine("a", "A", { height: 320, now: true })).toContain('/embed/?start=now"');
});

test("a title cannot end its attribute", () => {
  expect(embedLine("a", '1.3" <b> & on', { height: 320, now: false })).toContain('title="1.3&quot; &lt;b> &amp; on, a live circuit"');
});
