import { type KeyboardEvent, type PointerEvent, type RefObject, useEffect, useRef, useState } from "react";
import { READINGS, TALL, WIDE, WIDE_SCREEN } from "../lib/theremin";

const LAST = READINGS.length - 1;
/** Where the hand comes to rest, at 16 cm. */
const REST = 5 / LAST;

const INTRO = { delay: 700, length: 3400, turn: 0.62 };

const KEYS: Record<string, number> = { ArrowUp: 1, ArrowLeft: 1, ArrowDown: -1, ArrowRight: -1 };

const clamp = (value: number) => Math.max(0, Math.min(1, value));

/** The hand comes all the way in, then back a little. */
function introAt(time: number) {
  const done = clamp((time - INTRO.delay) / INTRO.length);
  return done < INTRO.turn
    ? done / INTRO.turn
    : 1 - ((done - INTRO.turn) / (1 - INTRO.turn)) * (1 - REST);
}

/**
 * A hand to drag in front of the sensor, with a mouse, a finger or the arrow keys. `nearness` goes
 * from 0 to 1. `stage` is the box the hand's path is drawn in.
 */
export function useTheremin(stage: RefObject<HTMLElement | null>) {
  const [nearness, setNearness] = useState(0);
  const [touched, setTouched] = useState(false);
  const intro = useRef(0);
  const index = Math.round(nearness * LAST);

  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      setNearness(REST);
      return;
    }
    const start = performance.now();
    const step = (now: number) => {
      setNearness(introAt(now - start));
      intro.current = now - start < INTRO.delay + INTRO.length ? requestAnimationFrame(step) : 0;
    };
    intro.current = requestAnimationFrame(step);
    return () => cancelAnimationFrame(intro.current);
  }, []);

  const take = () => {
    cancelAnimationFrame(intro.current);
    setTouched(true);
  };

  const follow = (event: PointerEvent) => {
    const box = stage.current?.getBoundingClientRect();
    if (!box) {
      return;
    }
    const { near, far } = window.matchMedia(WIDE_SCREEN).matches ? WIDE : TALL;
    const at = (point: typeof near) => ({
      x: box.left + (point.x / 100) * box.width,
      y: box.top + (point.y / 100) * box.height,
    });
    const from = at(far);
    const to = at(near);
    const path = { x: to.x - from.x, y: to.y - from.y };
    // The point on the hand's path that is closest to the pointer.
    setNearness(
      clamp(
        ((event.clientX - from.x) * path.x + (event.clientY - from.y) * path.y) /
          (path.x ** 2 + path.y ** 2),
      ),
    );
  };

  return {
    nearness,
    index,
    reading: READINGS[index] ?? READINGS[0],
    touched,
    handProps: {
      onPointerDown: (event: PointerEvent<HTMLElement>) => {
        // Keeps the browser from selecting text or dragging the picture. It also stops the focus.
        event.preventDefault();
        event.currentTarget.focus({ preventScroll: true });
        event.currentTarget.setPointerCapture(event.pointerId);
        take();
      },
      onPointerMove: (event: PointerEvent<HTMLElement>) => {
        if (event.currentTarget.hasPointerCapture(event.pointerId)) {
          follow(event);
        }
      },
      onKeyDown: (event: KeyboardEvent) => {
        const step = KEYS[event.key];
        if (step) {
          event.preventDefault();
          take();
          setNearness(clamp((index + step) / LAST));
        }
      },
    },
  };
}
