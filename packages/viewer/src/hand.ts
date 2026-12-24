// The one thing a hand does on the board at a time: it holds a button, touches a glass, or drags a
// knob or a stick. Whatever ends it, ends it here, so nothing it still had to do outlives it.

import type { Grace } from "./touch";

/** What one pointer does to a part, from when it lands until it lifts or is taken away. */
export interface Gesture {
  readonly kind: "press" | "glass" | "drag";
  /** What the gesture does goes through this, so a finger's waits out its grace. */
  readonly grace: Grace;
  /** Stops listening to the pointer, and gives the camera back. */
  readonly stop: () => void;
  /** Lets go of what the gesture holds, if it holds anything. `tapped` when the pointer lifted
   * within its grace. */
  readonly letGo: (tapped: boolean) => void;
}

export class Hand {
  private held: Gesture | null = null;

  get gesture(): Gesture | null {
    return this.held;
  }

  take(gesture: Gesture): void {
    this.held = gesture;
  }

  /** Ends the gesture, if there is one. A pointer that `lifted` does at once what still waited, so
   * a quick tap is never lost. Taken away, such as by a second finger or a window that lost focus,
   * what waited never goes. */
  end(lifted: boolean): void {
    const gesture = this.held;
    if (gesture === null) return;
    this.held = null;
    const tapped = lifted && gesture.grace.waiting;
    if (lifted) gesture.grace.open();
    else gesture.grace.drop();
    gesture.stop();
    gesture.letGo(tapped);
  }
}
