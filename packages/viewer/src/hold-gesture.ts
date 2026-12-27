/** Press and release of the circuit button behind the hold control. */
export interface HoldTarget {
  press(): void;
  release(): void;
}

export interface HoldGesture {
  keyDown(key: string, repeat: boolean): void;
  keyUp(key: string): void;
  pointerDown(id: number, button: number): void;
  /** `onControl` is true when this pointerup's target is the control, so its click follows. */
  pointerEnd(id: number, onControl: boolean): void;
  /** The pointer left the control while down. Its pointerup can still land on the control. */
  pointerLeave(id: number): void;
  /** The focus went elsewhere, as when another finger takes a slider. Only a key needs it. */
  blur(): void;
  /** The window blurred, or the page was hidden. */
  drop(): void;
  click(): void;
}

/** How long a click with no pointer or key before it holds the button. */
const CLICK_MS = 300;

/** Holds the circuit button while Space, Enter or a pointer is down, and releases it when that
 * gesture ends or {@link HoldGesture.drop} runs. The click the browser fires for that pointer
 * or key is ignored, so it does not press twice. A click after that, or a click with no pointer
 * or key before it, presses for {@link CLICK_MS}. A blur while a pointer is still down keeps
 * the click that follows ignored. A blur while only a key is down does not. */
export function holdGesture(target: HoldTarget): HoldGesture {
  let down = 0;
  const keys = new Set<string>();
  const pointers = new Set<number>();
  /** The click that belongs to the pointer or key that just ended. */
  let oweClick = false;
  let clickTimer: ReturnType<typeof setTimeout> | undefined;
  let settle: ReturnType<typeof setTimeout> | undefined;

  const press = () => {
    down += 1;
    if (down === 1) target.press();
  };
  const releaseOne = () => {
    if (down === 0) return;
    down -= 1;
    if (down === 0) target.release();
  };
  const cancelClick = () => {
    if (clickTimer === undefined) return;
    clearTimeout(clickTimer);
    clickTimer = undefined;
  };
  const cancelSettle = () => {
    if (settle === undefined) return;
    clearTimeout(settle);
    settle = undefined;
  };
  /** This pointer or key owns the click fired for it. A click after this turn does not. */
  const ownClick = () => {
    oweClick = true;
    cancelSettle();
  };
  const settleClick = () => {
    cancelSettle();
    settle = setTimeout(() => {
      settle = undefined;
      if (down === 0 && keys.size === 0 && pointers.size === 0) oweClick = false;
    }, 0);
  };
  /** Nothing is held, so a click from here on is a new one. */
  const releaseClick = () => {
    oweClick = false;
    cancelSettle();
  };

  const gesture: HoldGesture = {
    keyDown(key, repeat) {
      if (key !== " " && key !== "Enter") return;
      if (repeat || keys.has(key)) return;
      keys.add(key);
      ownClick();
      press();
    },
    keyUp(key) {
      if (!keys.delete(key)) return;
      releaseOne();
      if (keys.size === 0 && pointers.size === 0) settleClick();
    },
    pointerDown(id, button) {
      if (button !== 0 || pointers.has(id)) return;
      pointers.add(id);
      ownClick();
      press();
    },
    pointerEnd(id, onControl) {
      if (pointers.delete(id)) releaseOne();
      // A pointerup on the control is followed by its click. A pointerup anywhere else is not,
      // so the next click is a new press.
      if (onControl) {
        oweClick = true;
        settleClick();
        return;
      }
      if (pointers.size === 0 && keys.size === 0) releaseClick();
    },
    pointerLeave(id) {
      if (!pointers.delete(id)) return;
      oweClick = true;
      releaseOne();
    },
    blur() {
      if (pointers.size === 0) return gesture.drop();
      for (const _ of keys) releaseOne();
      keys.clear();
    },
    drop() {
      // A pointer that was still down owns the click that follows. A key does not, and neither
      // does a pointer that had already left.
      oweClick = pointers.size > 0;
      keys.clear();
      pointers.clear();
      cancelClick();
      cancelSettle();
      if (down === 0) return;
      down = 0;
      target.release();
    },
    click() {
      if (oweClick || down > 0) {
        oweClick = false;
        cancelSettle();
        return;
      }
      press();
      clickTimer = setTimeout(() => {
        clickTimer = undefined;
        releaseOne();
      }, CLICK_MS);
    },
  };
  return gesture;
}
