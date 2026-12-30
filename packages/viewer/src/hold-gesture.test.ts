import { afterEach, describe, expect, it, vi } from "vitest";
import { holdGesture, type HoldTarget } from "./hold-gesture";

function recording(): { target: HoldTarget; events: string[] } {
  const events: string[] = [];
  return {
    events,
    target: {
      press: () => events.push("press"),
      release: () => events.push("release"),
    },
  };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("hold gesture", () => {
  it("presses for a click with no pointer or key before it, then releases", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.click(0, 200);
    expect(events).toEqual(["press"]);
    vi.advanceTimersByTime(299);
    expect(events).toEqual(["press"]);
    vi.advanceTimersByTime(1);
    expect(events).toEqual(["press", "release"]);
  });

  it("presses once for a pointer, and ignores the click that follows", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.pointerDown(4, 0, 1000);
    hold.pointerEnd(4, true, 1100);
    hold.click(1, 1100);
    expect(events).toEqual(["press", "release"]);
    hold.click(0, 1101);
    expect(events).toEqual(["press", "release", "press"]);
    vi.advanceTimersByTime(300);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("ignores the click that ends a pointer hold a blur cut short", () => {
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.pointerDown(1, 0, 0);
    hold.drop();
    hold.pointerEnd(1, true, 100);
    hold.click(1, 100);
    expect(events).toEqual(["press", "release"]);
  });

  it("presses for a click after a key hold a blur cut short", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.keyDown(" ", false);
    hold.drop();
    hold.keyUp(" ");
    hold.click(0, 200);
    expect(events).toEqual(["press", "release", "press"]);
    vi.advanceTimersByTime(300);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("a blur cancels a click's release, so a later held key stays down", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.click(0, 200);
    vi.advanceTimersByTime(100);
    hold.drop();
    hold.keyDown(" ", false);
    vi.advanceTimersByTime(1000);
    expect(events).toEqual(["press", "release", "press"]);
    hold.keyUp(" ");
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("a click's release lets go of one hold, so a key pressed during it stays down", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.click(0, 200);
    hold.keyDown(" ", false);
    vi.advanceTimersByTime(300);
    expect(events).toEqual(["press"]);
    hold.keyUp(" ");
    expect(events).toEqual(["press", "release"]);
  });

  it("ignores the click when a pointer leaves and lifts on the control, and a later click presses", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.pointerDown(1, 0, 0);
    hold.pointerLeave(1);
    expect(events).toEqual(["press", "release"]);
    hold.pointerEnd(1, true, 100);
    hold.click(1, 100);
    expect(events).toEqual(["press", "release"]);
    hold.click(0, 101);
    vi.advanceTimersByTime(300);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("presses for a click after the pointer lifts off the control", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.pointerDown(1, 0, 0);
    hold.pointerLeave(1);
    hold.pointerEnd(1, false, 100);
    hold.click(0, 200);
    expect(events).toEqual(["press", "release", "press"]);
    vi.advanceTimersByTime(300);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("a blur after the pointer has left lets the next click press", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.pointerDown(1, 0, 0);
    hold.pointerLeave(1);
    hold.drop();
    hold.click(0, 200);
    vi.advanceTimersByTime(300);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("presses again for a key held, dropped, then pressed", () => {
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.keyDown(" ", false);
    hold.drop();
    expect(events).toEqual(["press", "release"]);
    hold.keyDown(" ", false);
    expect(events).toEqual(["press", "release", "press"]);
    hold.keyUp(" ");
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("presses again for a pointer held, dropped, then pressed", () => {
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.pointerDown(1, 0, 0);
    hold.drop();
    expect(events).toEqual(["press", "release"]);
    hold.pointerDown(1, 0, 0);
    expect(events).toEqual(["press", "release", "press"]);
    hold.pointerEnd(1, false, 100);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("ignores a repeated key and a second pointer with the same id", () => {
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.keyDown(" ", false);
    hold.keyDown(" ", true);
    hold.pointerDown(1, 0, 0);
    hold.pointerDown(1, 0, 0);
    expect(events).toEqual(["press"]);
    hold.keyUp(" ");
    expect(events).toEqual(["press"]);
    hold.pointerEnd(1, false, 100);
    expect(events).toEqual(["press", "release"]);
  });

  it("keeps a finger's hold when the focus goes to another control, and ends a key's", () => {
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.pointerDown(1, 0, 0);
    hold.blur();
    expect(events).toEqual(["press"]);
    hold.pointerEnd(1, true, 100);
    expect(events).toEqual(["press", "release"]);
    hold.keyDown(" ", false);
    hold.blur();
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("ignores a pointer's click however late a busy page gets it, whatever it says of the pointer", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    // Two quick taps, and both clicks after them. Firefox makes a click 0.2 s after its lift.
    hold.pointerDown(2, 0, 0);
    hold.pointerEnd(2, true, 80);
    hold.pointerDown(3, 0, 200);
    hold.pointerEnd(3, true, 280);
    vi.advanceTimersByTime(5000);
    hold.click(1, 80);
    hold.click(1, 466);
    vi.advanceTimersByTime(300);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("presses for a click a screen reader makes with no pointer, long after a finger's lift", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    hold.pointerDown(2, 0, 0);
    hold.pointerEnd(2, true, 2000);
    hold.click(1, 9000);
    vi.advanceTimersByTime(300);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });

  it("holds once for a screen reader's pointer, which lifts as it lands", () => {
    vi.useFakeTimers();
    const { target, events } = recording();
    const hold = holdGesture(target);
    const tap = (at: number) => {
      hold.pointerDown(1, 0, at);
      hold.pointerEnd(1, true, at + 1);
      hold.click(1, at + 1);
    };
    tap(0);
    vi.advanceTimersByTime(299);
    expect(events).toEqual(["press"]);
    vi.advanceTimersByTime(1);
    expect(events).toEqual(["press", "release"]);
    // A second one while the first holds is one longer hold.
    tap(1000);
    vi.advanceTimersByTime(200);
    tap(1200);
    vi.advanceTimersByTime(299);
    expect(events).toEqual(["press", "release", "press"]);
    vi.advanceTimersByTime(1);
    expect(events).toEqual(["press", "release", "press", "release"]);
  });
});
