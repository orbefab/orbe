// The sides a build can be seen from, the lens for each height, and the way from one to another.
// It holds no camera, so the marker, the keys and the camera all read the same numbers.
import { MathUtils, Spherical, Vector3 } from "three";
import { type Box, frameView, lens, MIN_DISTANCE_MM, opening, type Viewport } from "../camera-frame";

export type Side = "top" | "front" | "right" | "back" | "left" | "below";
/** A side, or the view a scene opens with. */
export type Place = Side | "home";

/** Straight above or below, as near as leaves the camera a way that is up. In radians. */
export const POLE = 1e-4;
/** How high a side is seen from, in radians from straight up: from a chair, so its top still shows. */
const CHAIR = (70 * Math.PI) / 180;

export const SIDES: Readonly<Record<Side, { readonly name: string; readonly polar: number; readonly azimuth: number }>> = {
  top: { name: "Top", polar: POLE, azimuth: 0 },
  front: { name: "Front", polar: CHAIR, azimuth: 0 },
  right: { name: "Right", polar: CHAIR, azimuth: Math.PI / 2 },
  back: { name: "Back", polar: CHAIR, azimuth: Math.PI },
  left: { name: "Left", polar: CHAIR, azimuth: -Math.PI / 2 },
  // Round the back, so the far edge stays at the top and left and right change places, as when a
  // hand turns a page. A board's underside is printed to be read that way.
  below: { name: "Below", polar: Math.PI - POLE, azimuth: Math.PI },
};

/** Where the camera stands: about the vertical and from straight up, in radians, how far, in mm, and
 * what it looks at. The distance is for the lens of {@link fovAt}. */
export interface Stand {
  readonly polar: number;
  readonly azimuth: number;
  readonly distance: number;
  readonly target: Vector3;
}

/** `angle` as the turn of at most half a circle that ends there. */
export const nearest = (angle: number): number => MathUtils.euclideanModulo(angle + Math.PI, 2 * Math.PI) - Math.PI;

/** Within this of a side, in radians, the camera is on it. */
const ON = 0.02;

/** The side the camera is on, upright, or null between them. */
export function sideAt(polar: number, azimuth: number): Side | null {
  for (const side of Object.keys(SIDES) as Side[]) {
    if (Math.abs(polar - SIDES[side].polar) < ON && Math.abs(nearest(azimuth - SIDES[side].azimuth)) < ON) return side;
  }
  return null;
}

/** Straight down, a wide lens leans every tall part outward over the holes beside it. So the lens
 * grows long as the camera comes over the build, and the picture is straight there. In degrees. */
const LONG = 8;
const LONG_UNTIL = (42 * Math.PI) / 180;
export const fovAt = (polar: number): number => MathUtils.lerp(Math.min(LONG, lens.fov), lens.fov, MathUtils.smoothstep(Math.min(polar, Math.PI - polar), 0, LONG_UNTIL));

/** How much further away the lens at `polar` stands for the same picture as the usual one. */
export const stretch = (polar: number): number => Math.tan((lens.fov * Math.PI) / 360) / Math.tan((fovAt(polar) * Math.PI) / 360);

/** Where the camera stands to show every box from `place`, or from the way it now looks. */
export function standFor(place: Place | Pick<Stand, "polar" | "azimuth">, boxes: readonly Box[], viewport: Viewport): Stand {
  const { polar, azimuth } = place === "home" ? opening() : typeof place === "string" ? SIDES[place] : place;
  const { target, distance } = frameView(boxes, viewport, { polar, azimuth, fov: fovAt(polar) });
  return { polar, azimuth, distance, target: new Vector3(...target) };
}

export const eyeOf = ({ polar, azimuth, distance, target }: Stand): Vector3 => new Vector3().setFromSpherical(new Spherical(distance, polar, azimuth)).add(target);

/** How long a swing takes, in seconds: a little for a small one, more for one through the table. */
export const swingTime = (from: Stand, to: Stand): number => {
  const turn = Math.abs(nearest(to.azimuth - from.azimuth)) * Math.sin((from.polar + to.polar) / 2);
  return 0.4 + 0.22 * Math.hypot(to.polar - from.polar, turn);
};

/** The stand `share`, 0 to 1, of the way from `from` to `to`, around the nearer side. */
export function swingAt(from: Stand, to: Stand, share: number): Stand {
  const eased = MathUtils.smootherstep(share, 0, 1);
  const polar = MathUtils.lerp(from.polar, to.polar, eased);
  // What the picture shows grows evenly, whatever the lens does on the way.
  const near = MathUtils.lerp(Math.log(from.distance / stretch(from.polar)), Math.log(to.distance / stretch(to.polar)), eased);
  return {
    polar,
    azimuth: from.azimuth + nearest(to.azimuth - from.azimuth) * eased,
    distance: Math.exp(near) * stretch(polar),
    target: from.target.clone().lerp(to.target, eased),
  };
}

/** Closer in on a spot by this much, and out again. */
const CLOSER = 2.4;

/** A second tap on a spot goes closer to it, and the next shows the whole build again, from the same
 * way. One finger or a mouse with no wheel can zoom and move this way. */
export function closer(now: Stand, spot: Vector3, boxes: readonly Box[], viewport: Viewport): Stand {
  const whole = standFor(now, boxes, viewport);
  if (now.distance < whole.distance / 1.5) return whole;
  return { ...now, target: spot, distance: Math.max(MIN_DISTANCE_MM * stretch(now.polar), whole.distance / CLOSER) };
}
