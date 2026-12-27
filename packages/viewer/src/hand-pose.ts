// How the hand is held and how large it is. Every style is made on these points, so a sensor sees the
// same hand whichever is worn: the palm lies on the origin and faces -Y, and the fingers point to
// -Z, a little bent. Lengths are mm on the bench.

import { Vector3 } from "three";

export interface Finger {
  /** From the knuckle to the end of the last bone. */
  readonly at: readonly Vector3[];
  readonly radius: number;
}

function finger(from: Vector3, side: number, down: number, lengths: readonly number[], radius: number): Finger {
  const at = [from];
  let bend = 0.05;
  for (const length of lengths) {
    const way = new Vector3(Math.sin(side) * Math.cos(bend), -Math.sin(bend), -Math.cos(side) * Math.cos(bend));
    at.push((at.at(-1) as Vector3).clone().addScaledVector(way, length));
    bend += down;
  }
  return { at, radius };
}

/** From the index finger to the little one, then the thumb. */
export const FINGERS: readonly Finger[] = [
  ...([[-10.2, -0.1, 0.92], [-3.5, -0.02, 1.04], [3.3, 0.05, 0.98], [9.9, 0.15, 0.78]] as const).map(([x, side, reach]) =>
    finger(new Vector3(x, 4.2, -10.5), side, 0.13, [11.5 * reach, 9 * reach, 7.6 * reach], 3)
  ),
  finger(new Vector3(-13, 3.8, 8), -0.85, 0.1, [11.5, 9.5], 3.3),
];

export const PALM = { size: [27, 7.4, 27], at: new Vector3(0, 4.2, 4) } as const;
export const WRIST = new Vector3(0, 4.4, 19.5);
export const ARM = { size: [17, 9, 15], at: new Vector3(0, 4.6, 28) } as const;
