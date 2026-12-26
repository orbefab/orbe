import { Color, SRGBColorSpace } from "three";
import { expect, test } from "vitest";
import { bloomsOf, glowColour, glowIntensity, litColour, litOnly, pixelDuty, pixelGlow, shownCurrent, UNLIT } from "./glow";

test("a pulse that has already fallen still draws at its peak, once", () => {
  expect(shownCurrent(0, 0.01)).toBe(0.01);
  expect(shownCurrent(0.004, 0.01)).toBe(0.01);
});

test("a current still near its peak draws as it is", () => {
  expect(shownCurrent(0.01, 0.01)).toBe(0.01);
  expect(shownCurrent(0.006, 0.01)).toBe(0.006);
  expect(shownCurrent(0, 0)).toBe(0);
});

test("an unlit LED is its plastic's colour darkened, so it reads as off, and black at full current", () => {
  const red = new Color("#d01010");
  const off = litColour(red, 0, new Color());
  expect(off.r).toBeCloseTo(red.r * UNLIT);
  expect(off.g / off.r).toBeCloseTo(red.g / red.r);
  expect(litColour(red, 1, new Color()).getHex()).toBe(0);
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
  expect(pixelGlow([0, 64, 128], into)).toBeCloseTo(0.7366, 3);
  expect(into.getHexString(SRGBColorSpace)).toBe("0080ff");
});

/** Each channel from 0 to 255 as the canvas shows `glow` at `intensity` over a surface of `base`
 * lit to its own colour, which the glow fades out as it brightens. The canvas clips each channel
 * at 1 and shows it in sRGB. */
function shown(glow: Color, intensity: number, base = new Color(0, 0, 0)): number[] {
  const lit = litColour(base, intensity, new Color()).add(glow.clone().multiplyScalar(intensity));
  const clipped = new Color(Math.min(1, lit.r), Math.min(1, lit.g), Math.min(1, lit.b));
  const out = { r: 0, g: 0, b: 0 };
  clipped.getRGB(out, SRGBColorSpace);
  return [out.r, out.g, out.b].map((channel) => Math.round(channel * 255));
}

// The canvas clips each channel at 1. Each colour as it shows there keeps the ratio of each
// channel to the brightest one that the LED latched, within 3 percent of full scale.
test.each([
  ["orange", [255, 138, 61]],
  ["blue", [32, 96, 255]],
  ["the knob dial's warm", [255, 96, 0]],
])("an addressable LED lit %s keeps its hue on the canvas", (_, rgb) => {
  const into = new Color();
  const intensity = pixelGlow(rgb, into);
  const canvas = shown(into, intensity);
  const ratios = canvas.map((channel) => channel / Math.max(...canvas));
  const latched = rgb.map((channel) => channel / Math.max(...rgb));
  for (const [channel, ratio] of ratios.entries()) expect(Math.abs(ratio - (latched[channel] as number)), `channel ${channel}`).toBeLessThan(0.03);
});

// A colour picker shows the 8-bit values as sRGB. With its brightest channel at 255 the LED
// shows as that colour, each channel within a level.
test.each([
  ["orange", [255, 138, 61]],
  ["blue", [32, 96, 255]],
  ["red", [255, 0, 0]],
  ["the knob dial's warm", [255, 96, 0]],
])("an addressable LED lit %s shows on the canvas as written", (_, rgb) => {
  const into = new Color();
  const canvas = shown(into, pixelGlow(rgb, into));
  for (const [channel, value] of canvas.entries()) expect(Math.abs(value - (rgb[channel] as number)), `channel ${channel} of ${canvas}`).toBeLessThanOrEqual(1);
});

// blocks/devkitc-button-led cycles its SK68XXMINI-HS through red, green and blue at 40 of 255.
// On its cream lens each colour's own channel leads the others by more than 48 levels.
test.each([
  ["red", [40, 0, 0], 0],
  ["green", [0, 40, 0], 1],
  ["blue", [0, 0, 40], 2],
])("an addressable LED dimmed to 40 of 255 in %s still shows its colour on a cream lens", (_, rgb, lead) => {
  const lens = new Color().setStyle("#e7e4dc", SRGBColorSpace);
  const into = new Color();
  const canvas = shown(into, pixelGlow(rgb, into), lens);
  const others = canvas.filter((_, channel) => channel !== lead);
  expect((canvas[lead] as number) - Math.max(...others), `${canvas}`).toBeGreaterThan(48);
});

// The halo spreads the light the LED gives, so it grows with the duty a level at a time: from
// nothing at 0, through half at 128, to all of it at 255, with no step bigger than the first.
test("an addressable LED's duty climbs a level at a time from 0 to 1", () => {
  const into = new Color();
  const duty = (level: number) => pixelDuty(pixelGlow([level, 0, 0], into));
  expect(duty(0)).toBe(0);
  expect(duty(255)).toBe(1);
  expect(duty(128)).toBeCloseTo(128 / 255, 4);
  for (let level = 1; level <= 255; level += 1) {
    const step = duty(level) - duty(level - 1);
    expect(step, `level ${level}`).toBeGreaterThan(0);
    expect(step, `level ${level}`).toBeLessThan(1.01 / 255);
  }
});

test("an addressable LED that is black, or not latched yet, does not glow", () => {
  const into = new Color(0.5, 0.5, 0.5);
  expect(pixelGlow([0, 0, 0], into)).toBe(0);
  expect(pixelGlow([], into)).toBe(0);
  expect([into.r, into.g, into.b]).toEqual([0.5, 0.5, 0.5]);
});

test("a scene blooms only the kinds of LED it has", () => {
  const led = { by: { kind: "current" } };
  const pixel = { by: { kind: "pixel" } };
  expect(bloomsOf([])).toEqual({ leds: false, pixels: false });
  expect(bloomsOf([led, led])).toEqual({ leds: true, pixels: false });
  expect(bloomsOf([pixel])).toEqual({ leds: false, pixels: true });
  expect(bloomsOf([led, pixel])).toEqual({ leds: true, pixels: true });
});

test("a bloom draws its passes only on a frame with a mesh on its layer, and blanks its halo once when the last goes dark", () => {
  let lit = false;
  const calls: string[] = [];
  const bloom = {
    update(frame: number) {
      calls.push(`draw ${frame}`);
    },
  };
  litOnly(bloom, () => lit, (frame: number) => calls.push(`clear ${frame}`));
  bloom.update(1);
  lit = true;
  bloom.update(2);
  bloom.update(3);
  lit = false;
  bloom.update(4);
  bloom.update(5);
  expect(calls).toEqual(["draw 2", "draw 3", "clear 4"]);
});
