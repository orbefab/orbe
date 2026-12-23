/** What orbe recorded when it ran the theremin, and the pictures it drew of it. */

/** A hand in front of the sensor, far to near, and the note it plays. 0 is silent. */
export const READINGS = [
  { cm: 100, hz: 0 },
  { cm: 46, hz: 0 },
  { cm: 36, hz: 306 },
  { cm: 28, hz: 401 },
  { cm: 22, hz: 492 },
  { cm: 16, hz: 607 },
  { cm: 11, hz: 718 },
  { cm: 6, hz: 850 },
] as const;

/** Percent of the picture's width and height. */
interface Point {
  x: number;
  y: number;
}

/**
 * Only the ring of lights changes with the hand. A strip holds the ring once per note, one above
 * the other, and lies over the picture at `x` and `y`.
 */
export interface Lights extends Point {
  width: number;
  height: number;
  frames: number;
}

export interface View {
  id: "tall" | "wide";
  width: number;
  height: number;
  /** Widths each picture comes in, when it comes in more than one. */
  widths?: readonly number[];
  sizes?: string;
  lights: Lights;
  sensor: Point;
  near: Point;
  far: Point;
}

const NOTES = READINGS.filter((reading) => reading.hz > 0).length;

/** Phones get a taller picture than wider screens. */
export const TALL: View = {
  id: "tall",
  width: 860,
  height: 882,
  lights: { x: 6.977, y: 49.887, width: 93.023, height: 50.113, frames: NOTES },
  sensor: { x: 63.26, y: 25.85 },
  near: { x: 78.6, y: 41.04 },
  far: { x: 85.12, y: 86.39 },
};

export const WIDE: View = {
  id: "wide",
  width: 1160,
  height: 779,
  widths: [1160, 1920],
  sizes: "(min-width: 1280px) 1160px, (min-width: 1024px) 91vw, 100vw",
  lights: { x: 41.667, y: 54.264, width: 50, height: 45.736, frames: NOTES },
  sensor: { x: 80.17, y: 39.28 },
  near: { x: 84.66, y: 49.94 },
  far: { x: 92.41, y: 86.26 },
};

/** Tailwind's `sm`, where the wide picture takes over. */
export const WIDE_SCREEN = "(min-width: 40rem)";

/** Where a hand is, from 0 (far) to 1 (near). */
export const handAt = ({ near, far }: View, nearness: number): Point => ({
  x: far.x + (near.x - far.x) * nearness,
  y: far.y + (near.y - far.y) * nearness,
});

/** The theremin in orbe's window, beside the chat. */
export const WINDOW_HANDS = [40, 25, 14, 6] as const;

export const WINDOW_LIGHTS: Lights = {
  x: 36.667,
  y: 52.5,
  width: 43.333,
  height: 47.5,
  frames: WINDOW_HANDS.length,
};
