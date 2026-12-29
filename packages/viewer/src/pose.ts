// Poses a drawn scene as one frame of its session shows it: each LED's glow, each screen's
// glass and its light, each switch's slide and each joint a value moves, such as a servo horn or a knob.
// The viewer runs it on every drawn frame, and the site's Block pictures run it once on the frame
// they draw.
import { Quaternion } from "three";
import { poseDiffuse } from "./diffuse";
import type { DrawnScene } from "./draw";
import { glowIntensity, litColour, pixelGlow, shownCurrent } from "./glow";
import type { FrameMessage, ScreenImage } from "./protocol";
import { lightScreen, showScreen } from "./screen";

const TAU = 2 * Math.PI;

/** Wraps a turn angle in radians into `(-π, π]`, so continuous knobs and encoders turn smoothly
 * across full revolutions without losing precision or flipping quaternion sign (`w >= 0`). */
export function wrapAngle(radians: number): number {
  const wrapped = (((radians + Math.PI) % TAU) + TAU) % TAU - Math.PI;
  return wrapped === -Math.PI ? Math.PI : wrapped;
}

/** Scratch for a turn joint's pose, so a frame allocates nothing. */
const turned = new Quaternion();

/** What a frame carries that the scene does not show: the time, what the cards read, the current
 * in each wire, and the LED currents and screens, which {@link changes} compares with what is
 * drawn. */
const UNDRAWN: ReadonlySet<string> = new Set<keyof FrameMessage>([
  "seq",
  "t_ps",
  "ratio",
  "pins",
  "world",
  "serial",
  "network",
  "currents",
  "diagnostics",
  "warning",
  "fault",
  "led_a",
  "screens",
]);

/** While a session plays, an LED's light must move by this share of itself, or this much of its
 * full light when it is dark, to draw again. Either is under one of a screen's 255 levels. */
const LIGHT_SHARE = 1 / 256;
const LIGHT_LEAST = 1 / 1024;

/** Whether two glasses show the same. A sketch that writes the same text again and again sends the
 * same glass each time. */
function sameGlass(a: ScreenImage, b: ScreenImage | undefined): boolean {
  return a === b || (b !== undefined && (Object.keys(a) as (keyof ScreenImage)[]).every((key) => a[key] === b[key]));
}

/** Whether `poseFrame` with `live` would show something else than the picture, which it last posed
 * from `drawn`. A field a frame gains counts until {@link UNDRAWN} names it. A session that stands
 * still shows its LEDs' exact light. */
export function changes(
  built: DrawnScene,
  drawn: FrameMessage | null,
  live: FrameMessage | null,
  peaks: readonly number[],
  screens: readonly (ScreenImage | undefined)[]
): boolean {
  if (drawn !== live) {
    if (drawn === null || live === null) return true;
    for (const key of new Set([...Object.keys(drawn), ...Object.keys(live)]) as Set<keyof FrameMessage>) {
      if (!UNDRAWN.has(key) && JSON.stringify(drawn[key]) !== JSON.stringify(live[key])) return true;
    }
  }
  if (built.screens.some(({ channel, shown }) => screens[channel] !== undefined && !sameGlass(screens[channel], shown))) return true;
  return built.glows.some(({ by, material }) => {
    if (by.kind !== "current") return false;
    const now = material.emissiveIntensity;
    const amps = live?.led_a[by.channel] ?? 0;
    const least = live?.state === "playing" ? Math.max(LIGHT_LEAST, now * LIGHT_SHARE) : 0;
    // The peak holds the drawn light until the next draw, so an LED that went out counts by its own.
    return [amps, shownCurrent(amps, peaks[by.channel] ?? 0)].some((next) => Math.abs(glowIntensity(next, by.full) - now) > least);
  });
}

/** Poses `built` as `live` shows it, or at rest when `live` is null. `peaks` is each LED
 * channel's brightest current since the previous drawn frame, and is reset to `live`'s. `screens`
 * is each screen's last glass, per `channels.screens`. */
export function poseFrame(
  built: DrawnScene,
  live: FrameMessage | null,
  peaks: number[],
  screens: readonly (ScreenImage | undefined)[]
): void {
  for (const glow of built.glows) {
    const { by } = glow;
    const intensity =
      by.kind === "current"
        ? glowIntensity(shownCurrent(live?.led_a[by.channel] ?? 0, peaks[by.channel] ?? 0), by.full)
        : pixelGlow(live?.pixel_rgb[by.channel] ?? [], glow.material.emissive);
    glow.material.emissiveIntensity = intensity;
    litColour(glow.base, intensity, glow.material.color);
    if (glow.clear !== undefined) {
      glow.material.opacity = intensity > 0 ? 1 : glow.clear;
      glow.material.depthWrite = intensity > 0;
    }
  }
  for (const body of built.diffused) poseDiffuse(body);
  const count = Math.max(peaks.length, live?.led_a.length ?? 0);
  for (let channel = 0; channel < count; channel += 1) peaks[channel] = live?.led_a[channel] ?? 0;
  peaks.length = count;
  for (const screen of built.screens) {
    const image = screens[screen.channel];
    if (image !== undefined && image !== screen.shown) showScreen(screen, image);
    lightScreen(screen, live?.screen_light?.[screen.channel] ?? 1);
  }
  for (const slide of built.slides) {
    slide.node.position.copy(slide.rest);
    if (live?.switches[slide.channel] === 1) slide.node.position.add(slide.delta);
  }
  for (const { node, rest, delta, channel, min, max, value } of built.sliders) {
    const at = (live?.params?.[channel] ?? value) - min;
    node.position.copy(rest).addScaledVector(delta, at / (max - min) - 0.5);
  }
  // Reset each turned node to its rest orientation first, then premultiply each joint's turn so
  // multiple turn joints on the same node (such as 2-axis tilt) compose instead of overwriting.
  for (const turn of built.turns) {
    turn.node.quaternion.copy(turn.rest);
  }
  for (const turn of built.turns) {
    const value = turn.horn ? (live?.horn_deg?.[turn.channel] ?? turn.value) : (live?.params?.[turn.channel] ?? turn.value);
    turned.setFromAxisAngle(turn.axis, wrapAngle(turn.angle(value)));
    turn.node.quaternion.premultiply(turned);
  }
}
