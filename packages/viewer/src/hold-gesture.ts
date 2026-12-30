/** Press and release of the circuit button behind the hold control. */
export interface HoldTarget {
  press(): void;
  release(): void;
}

/** `at` is each event's `timeStamp`, when the browser made it. A busy page gets it later. */
export interface HoldGesture {
  keyDown(key: string, repeat: boolean): void;
  keyUp(key: string): void;
  pointerDown(id: number, button: number, at: number): void;
  /** `onControl` is true when the pointer lifted on the control, so its click may follow. */
  pointerEnd(id: number, onControl: boolean, at: number): void;
  /** The pointer left the control while down. Its pointerup can still land on the control. */
  pointerLeave(id: number): void;
  /** The focus went elsewhere, as when another finger takes a slider. Only a key needs it. */
  blur(): void;
  /** The window blurred, or the page was hidden. */
  drop(): void;
  /** `detail` is the click's own count, 0 when no pointer made it. */
  click(detail: number, at: number): void;
}

/** How long a click with no pointer before it holds the button, in ms. */
const CLICK_MS = 300;
/** The most between the making of a pointer's lift and of its click, in ms. Chrome gives both one
 * time, and Firefox makes a finger's click about 0.2 s later. */
const OWN_CLICK_MS = 1000;
/** A pointer down for less than this, in ms, is no hand. TalkBack in Chrome and VoiceOver in Safari
 * press a control with a pointerdown, a pointerup and a click made at once. */
const HAND_MS = 20;

/** Holds the circuit button while Space, Enter or a pointer is down, and releases it when that
 * gesture ends or {@link HoldGesture.drop} runs. The click the browser fires for a pointer is
 * ignored however late it comes, so a tap does not press twice. It is told by its `detail` and by
 * when it was made, since Safari gives it another pointer's id. Any other click, as a voice command
 * or a script makes, presses for {@link CLICK_MS}, and so does a screen reader's pointer. */
export function holdGesture(target: HoldTarget): HoldGesture {
  let down = 0;
  const keys = new Set<string>();
  /** When each pointer that is down went down. */
  const pointers = new Map<number, number>();
  /** When a pointer last lifted on the control. */
  let lifted = Number.NEGATIVE_INFINITY;
  let clickTimer: ReturnType<typeof setTimeout> | undefined;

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
    if (clickTimer === undefined) return false;
    clearTimeout(clickTimer);
    clickTimer = undefined;
    return true;
  };
  /** Lets go of one hold after {@link CLICK_MS}, and at once of one that already waited to. */
  const releaseSoon = () => {
    if (cancelClick()) releaseOne();
    clickTimer = setTimeout(() => {
      clickTimer = undefined;
      releaseOne();
    }, CLICK_MS);
  };

  const gesture: HoldGesture = {
    keyDown(key, repeat) {
      if (key !== " " && key !== "Enter") return;
      if (repeat || keys.has(key)) return;
      keys.add(key);
      press();
    },
    keyUp(key) {
      if (keys.delete(key)) releaseOne();
    },
    pointerDown(id, button, at) {
      if (button !== 0 || pointers.has(id)) return;
      pointers.set(id, at);
      press();
    },
    pointerEnd(id, onControl, at) {
      if (onControl) lifted = at;
      const since = pointers.get(id);
      if (since === undefined) return;
      pointers.delete(id);
      if (onControl && at - since < HAND_MS) releaseSoon();
      else releaseOne();
    },
    pointerLeave(id) {
      if (pointers.delete(id)) releaseOne();
    },
    blur() {
      if (pointers.size === 0) return gesture.drop();
      for (const _ of keys) releaseOne();
      keys.clear();
    },
    drop() {
      keys.clear();
      pointers.clear();
      cancelClick();
      if (down === 0) return;
      down = 0;
      target.release();
    },
    click(detail, at) {
      if (down > 0 || (detail > 0 && at - lifted < OWN_CLICK_MS)) return;
      press();
      releaseSoon();
    },
  };
  return gesture;
}
