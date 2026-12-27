// What the marker, the keys and a tap ask of the view, and what the view tells them back. The camera
// attaches to it once it is there, and the marker follows the camera without a render of React's.
import type { Matrix4 } from "three";
import type { Place, Side } from "./sides";

/** What the camera does when asked. */
export interface Camera {
  /** Turns the view `left` and `up` radians about its target, as a drag does. */
  turn(left: number, up: number): void;
  /** Turns the view until it stands at `polar` from straight up and `azimuth` about it. */
  toward(polar: number, azimuth: number): void;
  /** Moves the view by a share of the canvas: 1 is its whole height. */
  move(x: number, y: number): void;
  /** Zooms in by `by` > 1, or out by `by` < 1. */
  zoom(by: number): void;
  /** Swings to a side, or back to where the view was when it is on that side already. */
  go(place: Place): void;
  /** Goes closer to what lies under a point of the page, and back out from close by. */
  closer(clientX: number, clientY: number): void;
  /** A hand is on the marker, whose drag never scrolls the page and so may go below the table. */
  hold(on: boolean): void;
}

/** Where the view stands. */
export interface Seen {
  /** The side it is on, or null between them. */
  readonly side: Side | null;
  /** It is the view the scene opens with. */
  readonly home: boolean;
}

export interface Pose {
  /** Turns the scene's own directions into the picture's. */
  readonly rotation: Matrix4;
  readonly polar: number;
  readonly azimuth: number;
}

export interface Turn extends Camera {
  attach(camera: Camera | null): void;
  /** The camera's word on where it stands, each time that changes. */
  tell(pose: Pose, seen: Seen): void;
  readonly seen: () => Seen;
  readonly onSeen: (listener: () => void) => () => void;
  /** Hears every pose, and at once the last one. */
  readonly onPose: (listener: (pose: Pose) => void) => () => void;
}

export function createTurn(): Turn {
  let to: Camera | null = null;
  let seen: Seen = { side: null, home: true };
  let pose: Pose | null = null;
  const seers = new Set<() => void>();
  const followers = new Set<(pose: Pose) => void>();
  return {
    attach(camera) {
      to = camera;
    },
    turn: (left, up) => to?.turn(left, up),
    toward: (polar, azimuth) => to?.toward(polar, azimuth),
    move: (x, y) => to?.move(x, y),
    zoom: (by) => to?.zoom(by),
    go: (place) => to?.go(place),
    closer: (x, y) => to?.closer(x, y),
    hold: (on) => to?.hold(on),
    tell(next, now) {
      pose = next;
      for (const follower of followers) follower(next);
      if (now.side === seen.side && now.home === seen.home) return;
      seen = now;
      for (const seer of seers) seer();
    },
    seen: () => seen,
    onSeen(listener) {
      seers.add(listener);
      return () => seers.delete(listener);
    },
    onPose(listener) {
      followers.add(listener);
      if (pose !== null) listener(pose);
      return () => followers.delete(listener);
    },
  };
}
