// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
import { Color, SRGBColorSpace } from "three";

/** The brightness reading's `full` current is intensity 1. */
export function glowIntensity(amps: number, full: number): number {
  if (!(amps > 0 && Number.isFinite(amps))) {
    return 0;
  }
  return amps / full;
}

/** An addressable LED's glow from the red, green and blue it latched, each 0 to 255, shown as
 * written. `into` becomes the latched colour with its brightest channel at 255, read as sRGB, as
 * a colour picker shows it, so a channel at 255 shows on the canvas as the colour the firmware
 * wrote. The intensity is how bright the brightest channel's duty looks: value / 255 as the
 * screen shows that much light, its sRGB encoding, 1 at 255 and 0.43 at 40. A dim LED is then
 * still its own colour over most of its lens. */
export function pixelGlow(rgb: readonly number[], into: Color): number {
  const [r = 0, g = 0, b = 0] = rgb;
  const peak = Math.max(r, g, b);
  if (!(peak > 0)) {
    return 0;
  }
  into.setRGB(r / peak, g / peak, b / peak, SRGBColorSpace);
  return peak >= 255 ? 1 : encoded(peak / 255);
}

/** `linear` light, 0 to 1, as sRGB encodes it for a screen. */
function encoded(linear: number): number {
  return linear < 0.0031308 ? linear * 12.92 : 1.055 * linear ** (1 / 2.4) - 0.055;
}

/** The duty, 0 to 1, of an addressable LED whose glow `pixelGlow` gave `intensity`: the light the
 * LED gives off, which its halo spreads. 128 of 255 is 0.5, so its halo is half of full's. */
export function pixelDuty(intensity: number): number {
  return intensity <= 0.04045 ? intensity / 12.92 : ((intensity + 0.055) / 1.055) ** 2.4;
}

/** The bloom passes a scene's glows need: one for LEDs lit by their current, one for addressable
 * LEDs. A scene mounts only those, so it pays for no pass it has nothing to bloom with. */
export function bloomsOf(glows: readonly { readonly by: { readonly kind: string } }[]): { leds: boolean; pixels: boolean } {
  return { leds: glows.some((glow) => glow.by.kind !== "pixel"), pixels: glows.some((glow) => glow.by.kind === "pixel") };
}

/** `bloom` with its passes run only on a frame `lit` says has a mesh on its layer. The first frame
 * after its last mesh goes dark calls `clear` with the renderer to blank the halo it drew. Any
 * other unlit frame draws no pass, so a scene with every LED off blooms for free. */
export function litOnly<Renderer, Rest extends unknown[]>(
  bloom: { update(renderer: Renderer, ...rest: Rest): void },
  lit: () => boolean,
  clear: (renderer: Renderer) => void
): void {
  const update = bloom.update.bind(bloom);
  let drawn = false;
  bloom.update = (renderer: Renderer, ...rest: Rest) => {
    if (lit()) {
      update(renderer, ...rest);
      drawn = true;
    } else if (drawn) {
      clear(renderer);
      drawn = false;
    }
  };
}

function luminance(colour: Color): number {
  return 0.2126 * colour.r + 0.7152 * colour.g + 0.0722 * colour.b;
}

/** `base` scaled to luminance 1, the bloom threshold. */
export function glowColour(base: Color): Color {
  const of = luminance(base);
  return of > 0 ? base.clone().multiplyScalar(1 / of) : new Color(1, 1, 1);
}

/** How much of its plastic's colour an unlit LED shows. A lens drawn at its full colour reads
 * as lit, so an unlit one is dark, tinted by its colour. */
export const UNLIT = 0.3;

/** The surface colour under a glow at `intensity`: `base` darkened by {@link UNLIT} at 0, fading
 * to black at 1. The light on the surface then adds nothing at intensity 1, so every colour
 * starts to bloom there. */
export function litColour(base: Color, intensity: number, into: Color): Color {
  return into.copy(base).multiplyScalar(UNLIT * Math.max(0, 1 - intensity));
}

/** The current to draw. `peak` is the brightest current since the previous drawn frame.
 * A pulse that has already fallen still shows once, so a short press cannot land between
 * frames and disappear. A current that is still near that peak draws as it is. */
export function shownCurrent(live: number, peak: number): number {
  return live < peak * 0.5 ? peak : live;
}
