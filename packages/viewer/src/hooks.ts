// React hooks the cards share: the latest frame, `get` read again whenever the session changes,
// traces of what it read, and the size of an element.

import { type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent, useEffect, useMemo, useRef, useState } from "react";
import type { FrameMessage, Ref } from "./protocol";
import { ReadRounds } from "./read-rounds";
import { type Got, gotField, gotOf, keepRead, Traces } from "./readings";
import type { SessionSource } from "./session";

/** How often a card redraws from frames at most, in ms. */
const REDRAW_MS = 100;

/** The latest frame, at most ten renders a second. */
export function useLatest(source: SessionSource): FrameMessage | null {
  const [frame, setFrame] = useState<FrameMessage | null>(null);
  useEffect(() => {
    let last = 0;
    let timer = 0;
    let pending: FrameMessage | null = null;
    const off = source.subscribe((message) => {
      if (message.type === "scene") {
        window.clearTimeout(timer);
        pending = null;
        setFrame(null);
        return;
      }
      if (message.type !== "frame") return;
      pending = message;
      const now = performance.now();
      window.clearTimeout(timer);
      if (now - last >= REDRAW_MS) {
        last = now;
        setFrame(message);
      } else {
        timer = window.setTimeout(() => {
          last = performance.now();
          setFrame(pending);
        }, REDRAW_MS - (now - last));
      }
    });
    return () => {
      off();
      window.clearTimeout(timer);
    };
  }, [source]);
  return frame;
}

/** Reads `ref` with `get`, as `orbe get` does. A command that never reached the session is a
 * missing reading with why. */
export function getOnce(source: SessionSource, ref: Ref): Promise<Got> {
  return source.send({ cmd: "get", ref }).then(gotOf, (error: unknown): Got => ({ ok: false, message: error instanceof Error ? error.message : String(error), hint: "" }));
}

/** Each of `refs` read with `get`, as {@link ReadRounds} paces it: again after every frame or
 * scene, at most every `period` ms of wall time while the session plays. A new scene empties
 * what was read at once, so a reading from the old circuit never shows, as does another session.
 * A change of `refs` keeps the readings of those still read until their next reply, as
 * {@link keepRead} says. `onRound` sees each
 * round's replies as they arrive, so a trace keeps every read, and `onReset` each new scene. */
export function useGets(
  source: SessionSource,
  refs: readonly Ref[],
  period: number,
  onRound?: (got: ReadonlyMap<Ref, Got>) => void,
  onReset?: () => void,
): ReadonlyMap<Ref, Got> {
  const [got, setGot] = useState<ReadonlyMap<Ref, Got>>(() => new Map());
  const key = refs.join(" ");
  const round = useRef({ onRound, onReset });
  round.current = { onRound, onReset };
  // The session the readings came from. Another one reads another circuit.
  const readFrom = useRef(source);
  useEffect(() => {
    const list = key === "" ? [] : (key.split(" ") as Ref[]);
    const same = readFrom.current === source;
    readFrom.current = source;
    setGot((now) => (same ? keepRead(now, list) : new Map()));
    if (list.length === 0) return;
    const rounds = new ReadRounds(
      source,
      list,
      period,
      (ref) => getOnce(source, ref),
      (next) => {
        round.current.onRound?.(next);
        setGot(next);
      },
      () => {
        round.current.onReset?.();
        setGot((now) => (now.size === 0 ? now : new Map()));
      },
    );
    return rounds.start();
  }, [source, key, period]);
  return got;
}

/** How many scenes the session has sent: a value that changes on every `open`. */
export function useScenes(source: SessionSource): number {
  const [scenes, setScenes] = useState(0);
  useEffect(
    () =>
      source.subscribe((message) => {
        if (message.type === "scene") setScenes((n) => n + 1);
      }),
    [source],
  );
  return scenes;
}

/** What `get` reads of `refs`, and the trace of each numeric field in `fields`, kept as the
 * replies arrive, under `<ref>#<field>`. */
export function useTraced(source: SessionSource, refs: readonly Ref[], fields: readonly string[], period: number) {
  const traces = useMemo(() => new Traces(), []);
  const key = refs.join(" ");
  useEffect(() => {
    traces.keep(new Set(refs.flatMap((ref) => fields.map((field) => `${ref}#${field}`))));
    // `key` stands for `refs`.
  }, [key, traces]);
  const got = useGets(
    source,
    refs,
    period,
    (round) => {
      for (const [ref, reading] of round) {
        for (const field of fields) {
          const value = gotField(reading, field);
          if (value !== null) traces.push(`${ref}#${field}`, value);
        }
      }
    },
    // A new scene is a new circuit, so no trace runs across it.
    () => traces.keep(new Set()),
  );
  return { got, trace: (ref: Ref, field: string) => traces.get(`${ref}#${field}`) };
}
export type Traced = ReturnType<typeof useTraced>;

/** An element's size in CSS px, zero while it is not there. */
export function useSize(node: HTMLElement | null): { readonly width: number; readonly height: number } {
  const [size, setSize] = useState({ width: 0, height: 0 });
  useEffect(() => {
    if (node === null) {
      setSize((now) => (now.width === 0 && now.height === 0 ? now : { width: 0, height: 0 }));
      return;
    }
    const measure = () => {
      const width = node.offsetWidth;
      const height = node.offsetHeight;
      setSize((now) => (now.width === width && now.height === height ? now : { width, height }));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [node]);
  return size;
}

/** How long a button is held before it repeats, in ms. */
const HOLD_MS = 280;

/** Props for a button that acts on press, then every `every` ms while held, until the finger or
 * the button lifts. `done` runs once when a hold ends. Enter or Space acts once. */
export function useRepeat(act: () => void, done?: () => void, every = 50) {
  const timer = useRef(0);
  const latest = useRef({ act, done });
  latest.current = { act, done };
  const held = useRef(false);
  const stop = () => {
    window.clearTimeout(timer.current);
    window.clearInterval(timer.current);
    if (!held.current) return;
    held.current = false;
    latest.current.done?.();
  };
  useEffect(() => stop, []);
  return {
    onPointerDown: (event: ReactPointerEvent<HTMLElement>) => {
      if (event.button !== 0) return;
      event.preventDefault();
      event.currentTarget.setPointerCapture(event.pointerId);
      held.current = true;
      latest.current.act();
      window.clearTimeout(timer.current);
      window.clearInterval(timer.current);
      timer.current = window.setTimeout(() => {
        timer.current = window.setInterval(() => latest.current.act(), every);
      }, HOLD_MS);
    },
    onPointerUp: stop,
    onPointerCancel: stop,
    onLostPointerCapture: stop,
    onKeyDown: (event: ReactKeyboardEvent<HTMLElement>) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      event.preventDefault();
      latest.current.act();
      latest.current.done?.();
    },
  };
}
