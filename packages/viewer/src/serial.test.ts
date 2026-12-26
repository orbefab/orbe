import { describe, expect, test } from "vitest";
import { applyPorts, applySerial, EMPTY_SERIAL, EMPTY_VIEWS, SERIAL_HOLD, SERIAL_TRIMMED, serialReplay, serialShown } from "./serial";

describe("applySerial", () => {
  test("a from behind the caught-up length replaces even without the flag", () => {
    const shown = applySerial(EMPTY_SERIAL, { from: 0, text: "abcd" });
    expect(applySerial(shown, { from: 0, text: "ab" })).toEqual({ text: "ab", end: 2, trimmed: false });
  });

  test("a page holds the tail and keeps the cut on a character", () => {
    const chunk = `${"é".repeat(3000)}z`;
    const view = applySerial(EMPTY_SERIAL, { from: 0, text: chunk, replace: true });
    const bytes = new TextEncoder().encode(view.text);
    expect(view.end).toBe(new TextEncoder().encode(chunk).length);
    expect(bytes.length).toBeLessThanOrEqual(SERIAL_HOLD);
    expect(chunk.endsWith(view.text)).toBe(true);
    expect(view.text.startsWith("é")).toBe(true);
    expect(view.trimmed).toBe(true);
    expect(serialShown(view)).toBe(`${SERIAL_TRIMMED}\n${view.text}`);
  });

  test("a trimmed replace says what the join left out, and an empty replace clears it", () => {
    const tail = "B".repeat(100);
    const view = applySerial(EMPTY_SERIAL, { from: 1000, text: tail, replace: true, trimmed: true });
    expect(view).toEqual({ text: tail, end: 1100, trimmed: true });
    expect(serialShown(view)).toBe(`${SERIAL_TRIMMED}\n${tail}`);
    expect(serialReplay(new Map([["left USART0", view]]))).toEqual([
      { ref: "left", port: "USART0", from: 1000, text: tail, replace: true, trimmed: true },
    ]);
    expect(applySerial(view, { from: 0, text: "", replace: true })).toEqual(EMPTY_SERIAL);
  });
});

test("two boards that print at once keep a text each, in the order they first printed", () => {
  const right = { ref: "right", port: "USART0" };
  const left = { ref: "left", port: "USART0" };
  const first = applyPorts(EMPTY_VIEWS, [{ ...right, from: 0, text: "wor" }]);
  const second = applyPorts(first, [
    { ...left, from: 0, text: "hello" },
    { ...right, from: 3, text: "ld" },
  ]);
  expect([...second].map(([port, view]) => [port, view.text])).toEqual([
    ["right USART0", "world"],
    ["left USART0", "hello"],
  ]);
  expect(serialReplay(EMPTY_VIEWS)).toBeUndefined();
});
