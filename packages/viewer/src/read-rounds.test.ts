import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { FrameMessage, FrameState, Ref, SceneMessage, ToViewer } from "./protocol";
import { ReadRounds } from "./read-rounds";
import type { Got } from "./readings";
import type { SessionSource } from "./session";

const scene = { type: "scene" } as unknown as SceneMessage;
const frame = (t_ps: number, state: FrameState = "paused", seq = 0): FrameMessage =>
  ({ type: "frame", seq, t_ps, state, pins: [], led_a: [], switches: [], pixel_rgb: [], diagnostics: 0 }) as FrameMessage;

/** A session whose `get @ldr` answers with `volts`, each reply held until `answer` runs. With
 * `replay`, it sends each new listener the scene it shows, as a real source does. */
function session({ replay = false } = {}) {
  const listeners = new Set<(message: ToViewer) => void>();
  const pending: (() => void)[] = [];
  const state = { volts: 4.154, asked: 0 };
  const source: SessionSource = {
    subscribe(listener) {
      listeners.add(listener);
      if (replay) listener(scene);
      return () => listeners.delete(listener);
    },
    send: () => Promise.reject(new Error("unused")),
    close() {},
  };
  const readOne = (_ref: Ref) => {
    state.asked += 1;
    const volts = state.volts;
    return new Promise<Got>((resolve) => pending.push(() => resolve({ ok: true, kind: "pin", value: { v: volts } })));
  };
  return {
    source,
    readOne,
    state,
    emit: (message: ToViewer) => {
      for (const listener of listeners) listener(message);
    },
    /** Answers every read asked so far, and lets their replies land. */
    answer: async () => {
      for (const reply of pending.splice(0)) reply();
      await vi.advanceTimersByTimeAsync(0);
    },
  };
}

describe("ReadRounds", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  test("a new scene at the same paused time reads again, and the old reading is gone before the new one comes", async () => {
    const live = session();
    const shown: (number | null)[] = [];
    const rounds = new ReadRounds(
      live.source,
      ["@ldr.a"],
      100,
      live.readOne,
      (got) => shown.push((got.get("@ldr.a") as { value: { v: number } }).value.v),
      () => shown.push(null),
    );
    const stop = rounds.start();
    live.emit(scene);
    live.emit(frame(0));
    await live.answer();
    await live.answer();
    expect(shown.at(-1)).toBe(4.154);
    // `orbe open` of the same circuit with more light, while paused at t = 0.
    live.state.volts = 1.435;
    live.emit(scene);
    live.emit(frame(0));
    expect(shown.at(-1)).toBeNull();
    await live.answer();
    await live.answer();
    expect(shown.at(-1)).toBe(1.435);
    stop();
  });

  test("a round that began before a new scene is dropped and read again", async () => {
    const live = session();
    const shown: number[] = [];
    const stop = new ReadRounds(live.source, ["@ldr.a"], 100, live.readOne, (got) => shown.push((got.get("@ldr.a") as { value: { v: number } }).value.v), () => {}).start();
    await live.answer();
    expect(shown).toEqual([4.154]);
    live.emit(frame(0, "paused", 1));
    // The read for that frame is out when the new scene comes.
    live.state.volts = 1.435;
    live.emit(scene);
    await live.answer();
    await live.answer();
    expect(shown).toEqual([4.154, 1.435]);
    stop();
  });

  test("a frame at the same time, such as a `set` while paused, reads again", async () => {
    const live = session();
    const shown: number[] = [];
    const stop = new ReadRounds(live.source, ["@ldr.a"], 100, live.readOne, (got) => shown.push((got.get("@ldr.a") as { value: { v: number } }).value.v), () => {}).start();
    await live.answer();
    live.state.volts = 2.5;
    live.emit(frame(0, "paused", 1));
    await live.answer();
    expect(shown).toEqual([4.154, 2.5]);
    // Nothing new from the session, nothing read.
    const asked = live.state.asked;
    await vi.advanceTimersByTimeAsync(1000);
    expect(live.state.asked).toBe(asked);
    stop();
  });

  test("the scene a source sends a new listener is the circuit already shown, so it resets nothing", async () => {
    // A pin filter that changes the refs read starts new rounds on the same session.
    const live = session({ replay: true });
    let resets = 0;
    const shown: number[] = [];
    const stop = new ReadRounds(live.source, ["@ldr.a"], 100, live.readOne, (got) => shown.push((got.get("@ldr.a") as { value: { v: number } }).value.v), () => (resets += 1)).start();
    await live.answer();
    expect({ resets, shown }).toEqual({ resets: 0, shown: [4.154] });
    // A scene that comes later is a new circuit.
    live.emit(scene);
    expect(resets).toBe(1);
    stop();
  });

  test("while playing, frames read at most one round each period", async () => {
    const live = session();
    const stop = new ReadRounds(live.source, ["@ldr.a"], 100, live.readOne, () => {}, () => {}).start();
    await live.answer();
    for (let k = 1; k <= 10; k += 1) {
      live.emit(frame(k * 1e9, "playing", k));
      await live.answer();
      await vi.advanceTimersByTimeAsync(10);
    }
    // 100 ms of frames, every 10 ms: the first read, and one a period after it.
    expect(live.state.asked).toBeLessThanOrEqual(3);
    stop();
  });
});
