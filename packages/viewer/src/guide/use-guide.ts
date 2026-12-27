// Which step of the build guide shows, and what moves it on: the buttons, the keys and a tap.

import { type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { builtBefore, goOnAt, type Guide, keepStep, keptStep } from "./guide";
import type { Play } from "./stage";

export interface GuideNow {
  readonly guide: Guide;
  /** 0 is the list of what one needs, then each step. */
  readonly step: number;
  /** Where the person was when they last looked, or 0. */
  readonly kept: number;
  /** They went past the last step. */
  readonly done: boolean;
  /** What they built from the steps for the circuit before this one. */
  readonly has: ReadonlySet<string>;
  readonly playing: boolean;
  /** The step has something to play, and has played it. */
  readonly played: boolean;
  readonly plays: boolean;
  /** The person has turned the view away from the step's own. */
  readonly turned: boolean;
  readonly play: RefObject<Play>;
  /** The bar's piece of this step, which fills as it plays. */
  readonly filling: RefObject<HTMLElement | null>;
  /** Past the last step the build is done, and the person goes to try it. */
  readonly go: (step: number) => void;
  /** From the first step, as if nothing were built. */
  readonly again: () => void;
  /** Pauses, goes on, or plays the step again. */
  readonly toggle: () => void;
  readonly onTick: () => void;
  readonly onHand: () => void;
  readonly straight: () => void;
}

const TYPES = "input, textarea, select, [contenteditable=true], [role=tablist]";
const NOTHING: ReadonlySet<string> = new Set();

/** The steps, while `open` shows them. Leaving and coming back finds the step as it was left.
 * `scrolls` is a page that takes the space bar to scroll. `finish` is past the last step. */
export function useGuide({ guide, open, box, scrolls, reframe, finish }: { guide: Guide | undefined; open: boolean; box: HTMLElement | null; scrolls: boolean; reframe: () => void; finish: () => void }): GuideNow | null {
  const [step, setStep] = useState(0);
  const [kept, setKept] = useState(() => (guide === undefined ? 0 : keptStep(guide)));
  const [has, setHas] = useState(NOTHING);
  const [run, setRun] = useState({ playing: false, played: false, plays: false });
  const [turned, setTurned] = useState(false);
  const play = useRef<Play>({ step: 0, t: 0, playing: false, long: 0, still: false });
  const filling = useRef<HTMLElement | null>(null);
  const count = guide?.steps.length ?? 0;
  const done = count > 0 && kept > count;

  const onTick = useCallback(() => {
    const { t, long, playing } = play.current;
    if (filling.current !== null) filling.current.style.transform = `scaleX(${long === 0 ? 1 : Math.min(1, t / long)})`;
    const next = { playing, played: t >= long, plays: long > 0 };
    setRun((was) => (was.playing === next.playing && was.played === next.played && was.plays === next.plays ? was : next));
  }, []);
  /** Shows a step. `still` shows it as it is once it has played. */
  const show = useCallback((next: number, still: boolean) => {
    const playing = next > 0 && !still;
    play.current = { step: next, t: 0, playing, long: 1, still };
    setStep(next);
    setTurned(false);
    setRun({ playing, played: false, plays: playing });
  }, []);
  const end = useRef(finish);
  end.current = finish;
  const go = useCallback(
    (to: number) => {
      if (guide === undefined) return;
      const next = Math.max(0, Math.min(count + 1, to));
      // The list of parts is a look aside, so the step stays kept.
      if (next > 0) {
        keepStep(guide, next);
        setKept(next);
      }
      if (next > count) end.current();
      else show(next, false);
    },
    [count, guide, show],
  );
  const again = useCallback(() => {
    setHas(NOTHING);
    go(1);
  }, [go]);
  // Steps for a changed circuit go on with what the person has on the desk by now.
  const last = useRef<{ guide: Guide; kept: number } | null>(null);
  useEffect(() => {
    if (guide === undefined) return;
    const was = last.current;
    let at = keptStep(guide);
    if (was !== null && was.guide !== guide && was.kept > 0) {
      const built = builtBefore(was.guide, was.kept);
      setHas(built);
      at = goOnAt(guide, built);
      keepStep(guide, at);
    }
    setKept(at);
    last.current = { guide, kept: at };
  }, [guide]);
  useEffect(() => {
    if (last.current !== null && last.current.guide === guide) last.current.kept = kept;
  }, [guide, kept]);
  // Opened, it stands where the person left it, with nothing moving until they ask.
  const shown = useRef<Guide | null>(null);
  useEffect(() => {
    if (guide === undefined) return;
    if (!open) {
      play.current.playing = false;
      setTurned(false);
      shown.current = null;
      return;
    }
    const again = shown.current !== null && shown.current !== guide;
    shown.current = guide;
    show(Math.min(count, last.current?.kept ?? kept), !again);
    // Only opening it or another guide.
  }, [open, guide]);
  const toggle = useCallback(() => {
    const now = play.current;
    if (now.long === 0) return;
    if (now.playing) now.playing = false;
    else {
      if (now.t >= now.long) now.t = 0;
      now.playing = true;
      now.still = false;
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

  const act = useRef({ step, open, toggle, go });
  act.current = { step, open, toggle, go };
  useEffect(() => {
    if (guide === undefined) return;
    const onKey = (event: KeyboardEvent) => {
      const { step, open, toggle, go } = act.current;
      if (!open || event.ctrlKey || event.metaKey || event.altKey || box?.closest("[inert]") != null) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest(TYPES) != null) return;
      const { key } = event;
      if (key === "ArrowRight" && step < count) go(step + 1);
      else if (key === "ArrowLeft") go(step - 1);
      else if (key === " " && !scrolls && target?.closest("button, a") == null) step === 0 ? go(1) : toggle();
      else return;
      event.preventDefault();
      event.stopPropagation();
    };
    // Before the viewer's own keys.
    window.addEventListener("keydown", onKey, { capture: true });
    return () => window.removeEventListener("keydown", onKey, { capture: true });
  }, [box, count, guide, scrolls]);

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
      else if (share > 0.7 && act.current.step < count) act.current.go(act.current.step + 1);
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
    () => (guide === undefined ? null : { guide, step, kept, done, has, ...run, turned, play, filling, go, again, toggle, onTick, onHand, straight }),
    [guide, step, kept, done, has, run, turned, go, again, toggle, onTick, onHand, straight],
  );
}
