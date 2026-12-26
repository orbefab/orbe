// Which step of the build guide shows, and what moves it on: the buttons, the keys and a tap.

import { type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type Guide, keepStep, keptStep } from "./guide";
import type { Play } from "./stage";

export interface GuideNow {
  readonly guide: Guide;
  /** The guide shows. */
  readonly open: boolean;
  /** 0 is the list of what one needs, then each step, then one more, the circuit at work. */
  readonly step: number;
  readonly atEnd: boolean;
  readonly playing: boolean;
  /** The step has something to play, and has played it. */
  readonly played: boolean;
  readonly plays: boolean;
  /** The person has turned the view away from the step's own. */
  readonly turned: boolean;
  /** Where the person was when they left, or 0. */
  readonly kept: number;
  readonly play: RefObject<Play>;
  /** The bar's piece of this step, which fills as it plays. */
  readonly filling: RefObject<HTMLElement | null>;
  readonly start: () => void;
  readonly leave: () => void;
  readonly go: (step: number) => void;
  /** Pauses, goes on, or plays the step again. */
  readonly toggle: () => void;
  readonly onTick: () => void;
  readonly onHand: () => void;
  readonly straight: () => void;
}

const TYPES = "input, textarea, select, [contenteditable=true]";

/** `alone` is a guide that has the whole view, whose keys are its own. `scrolls` is a page that
 * takes the space bar to scroll. */
export function useGuide(guide: Guide | undefined, box: HTMLElement | null, alone: boolean, scrolls: boolean, reframe: () => void, startOpen: boolean): GuideNow | null {
  const [open, setOpen] = useState(startOpen);
  const [step, setStep] = useState(0);
  const [kept, setKept] = useState(0);
  const [run, setRun] = useState({ playing: false, played: false, plays: false });
  const [turned, setTurned] = useState(false);
  const play = useRef<Play>({ step: 0, t: 0, playing: false, long: 0 });
  const filling = useRef<HTMLElement | null>(null);
  const count = guide?.steps.length ?? 0;

  const onTick = useCallback(() => {
    const { t, long, playing } = play.current;
    if (filling.current !== null) filling.current.style.transform = `scaleX(${long === 0 ? 1 : t / long})`;
    const next = { playing, played: t >= long, plays: long > 0 };
    setRun((was) => (was.playing === next.playing && was.played === next.played && was.plays === next.plays ? was : next));
  }, []);
  const go = useCallback(
    (to: number) => {
      if (guide === undefined) return;
      const next = Math.max(0, Math.min(count + 1, to));
      play.current = { step: next, t: 0, playing: next > 0 && next <= count, long: 1 };
      setStep(next);
      setTurned(false);
      setRun({ playing: play.current.playing, played: false, plays: play.current.playing });
      // The end starts over, since the build is done.
      const at = next > count ? 0 : next;
      keepStep(guide, at);
      setKept(at);
    },
    [count, guide],
  );
  // A guide comes with its scene, and goes on where the person left it.
  useEffect(() => {
    if (guide === undefined) return;
    const at = keptStep(guide);
    setKept(at);
    if (open) go(at);
    // Only another guide starts it over.
  }, [guide]);
  const start = useCallback(() => {
    setOpen(true);
    go(kept);
  }, [go, kept]);
  const leave = useCallback(() => {
    setOpen(false);
    play.current = { ...play.current, playing: false };
    setTurned(false);
  }, []);
  const toggle = useCallback(() => {
    const now = play.current;
    if (now.long === 0) return;
    if (now.playing) now.playing = false;
    else {
      if (now.t >= now.long) now.t = 0;
      now.playing = true;
      if (turned) reframe();
      setTurned(false);
    }
    onTick();
  }, [onTick, reframe, turned]);
  /** A turn of the view stops the step, so nothing moves under the hand. */
  const onHand = useCallback(() => {
    play.current.playing = false;
    setTurned(true);
    onTick();
  }, [onTick]);
  const straight = useCallback(() => {
    reframe();
    setTurned(false);
  }, [reframe]);

  const act = useRef({ step, open, toggle, go, leave });
  act.current = { step, open, toggle, go, leave };
  useEffect(() => {
    if (!alone || guide === undefined) return;
    const onKey = (event: KeyboardEvent) => {
      const { step, open, toggle, go, leave } = act.current;
      if (!open || step > count || event.ctrlKey || event.metaKey || event.altKey || box?.closest("[inert]") != null) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest(TYPES) != null) return;
      const { key } = event;
      if (key === "ArrowRight") go(step + 1);
      else if (key === "ArrowLeft") go(step - 1);
      else if (key === "Escape") leave();
      else if (key === " " && !scrolls && target?.closest("button, a") == null) step === 0 ? go(1) : toggle();
      else return;
      event.preventDefault();
      event.stopPropagation();
    };
    // Before the viewer's own keys.
    window.addEventListener("keydown", onKey, { capture: true });
    return () => window.removeEventListener("keydown", onKey, { capture: true });
  }, [alone, box, count, guide, scrolls]);

  // A short tap of a finger on the picture's right side goes on, and on its left side back.
  useEffect(() => {
    if (box === null || guide === undefined) return;
    let down: { id: number; x: number; y: number; at: number } | null = null;
    const start = (event: PointerEvent) => {
      const { open, step } = act.current;
      const only = down === null && event.isPrimary && event.pointerType === "touch" && event.target instanceof HTMLCanvasElement;
      down = only && open && step > 0 && step <= count ? { id: event.pointerId, x: event.clientX, y: event.clientY, at: performance.now() } : null;
    };
    const end = (event: PointerEvent) => {
      const tap = down;
      down = null;
      if (tap === null || tap.id !== event.pointerId || performance.now() - tap.at > 400 || Math.hypot(event.clientX - tap.x, event.clientY - tap.y) > 10) return;
      const { left, width } = box.getBoundingClientRect();
      const share = (event.clientX - left) / width;
      if (share < 0.3) act.current.go(act.current.step - 1);
      else if (share > 0.7) act.current.go(act.current.step + 1);
    };
    const drop = () => {
      down = null;
    };
    box.addEventListener("pointerdown", start, { capture: true });
    box.addEventListener("pointerup", end, { capture: true });
    box.addEventListener("pointercancel", drop, { capture: true });
    return () => {
      box.removeEventListener("pointerdown", start, { capture: true });
      box.removeEventListener("pointerup", end, { capture: true });
      box.removeEventListener("pointercancel", drop, { capture: true });
    };
  }, [box, count, guide]);

  return useMemo(
    () => (guide === undefined ? null : { guide, open, step, atEnd: step > count, ...run, turned, kept, play, filling, start, leave, go, toggle, onTick, onHand, straight }),
    [guide, open, step, count, run, turned, kept, start, leave, go, toggle, onTick, onHand, straight],
  );
}
