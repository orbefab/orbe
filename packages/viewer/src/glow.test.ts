import { Color } from "three";
import { expect, test } from "vitest";
import { glowColour, glowIntensity, pixelGlow, shownCurrent } from "./glow";

test("a pulse that has already fallen still draws at its peak, once", () => {
  expect(shownCurrent(0, 0.01)).toBe(0.01);
  expect(shownCurrent(0.004, 0.01)).toBe(0.01);
});

test("a current still near its peak draws as it is", () => {
  expect(shownCurrent(0.01, 0.01)).toBe(0.01);
  expect(shownCurrent(0.006, 0.01)).toBe(0.006);
  expect(shownCurrent(0, 0)).toBe(0);
});

test("full current is intensity 1, and the glow colour is luminance 1", () => {
  expect(glowIntensity(0.01, 0.01)).toBe(1);
  const colour = glowColour(new Color("#e0b0a4"));
  const luminance = 0.2126 * colour.r + 0.7152 * colour.g + 0.0722 * colour.b;
  expect(luminance).toBeCloseTo(1, 5);
});

test("an addressable LED's brightest channel at 255 is intensity 1, in its own colour with that channel at 1", () => {
  const into = new Color();
  expect(pixelGlow([255, 0, 0], into)).toBe(1);
  expect([into.r, into.g, into.b]).toEqual([1, 0, 0]);
  expect(pixelGlow([0, 64, 128], into)).toBeCloseTo(128 / 255, 10);
  expect([into.r, into.g, into.b]).toEqual([0, 0.5, 1]);
});

// The canvas clips each channel at 1. Each colour as it shows there keeps the ratio of each
// channel to the brightest one that the LED latched, within 3 percent of full scale.
test.each([
  ["orange", [255, 138, 61]],
  ["blue", [32, 96, 255]],
  ["the knob dial's warm", [255, 96, 0]],
])("an addressable LED lit %s keeps its hue on the canvas", (_, rgb) => {
  const into = new Color();
  const intensity = pixelGlow(rgb, into);
  const shown = [into.r, into.g, into.b].map((channel) => Math.min(1, channel * intensity));
  const ratios = shown.map((channel) => channel / Math.max(...shown));
  const latched = rgb.map((channel) => channel / Math.max(...rgb));
  for (const [channel, ratio] of ratios.entries()) expect(Math.abs(ratio - (latched[channel] as number)), `channel ${channel}`).toBeLessThan(0.03);
});

test("an addressable LED that is black, or not latched yet, does not glow", () => {
  const into = new Color(0.5, 0.5, 0.5);
  expect(pixelGlow([0, 0, 0], into)).toBe(0);
  expect(pixelGlow([], into)).toBe(0);
  expect([into.r, into.g, into.b]).toEqual([0.5, 0.5, 0.5]);
});
