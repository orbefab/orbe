import { describe, expect, test } from "vitest";
import { applyNetwork, EMPTY_NETWORK, lineTime, NETWORK_HOLD, networkReplay } from "./network";

const line = (k: number) => ({ t_ps: k * 1e9, text: `mqtt broker pub cmd/relay ${k}` });
const lines = (from: number, count: number) => Array.from({ length: count }, (_, k) => line(from + k));

describe("applyNetwork", () => {
  test("lines append once and in order", () => {
    const first = applyNetwork(EMPTY_NETWORK, { from: 0, lines: lines(0, 2) });
    const second = applyNetwork(first, { from: 2, lines: lines(2, 1) });
    expect(second).toEqual({ lines: lines(0, 3), end: 3, trimmed: false });
  });

  test("a replace, or a from that is not where the page stopped, drops what it shows", () => {
    const shown = applyNetwork(EMPTY_NETWORK, { from: 0, lines: lines(0, 3) });
    expect(applyNetwork(shown, { from: 0, lines: [], replace: true })).toEqual(EMPTY_NETWORK);
    expect(applyNetwork(shown, { from: 7, lines: lines(7, 1) })).toEqual({ lines: lines(7, 1), end: 8, trimmed: false });
    expect(applyNetwork(shown, { from: 40, lines: lines(40, 2), replace: true, trimmed: true })).toEqual({ lines: lines(40, 2), end: 42, trimmed: true });
  });

  test("a page holds the last lines and says it left earlier ones out", () => {
    let view = EMPTY_NETWORK;
    for (let from = 0; from < 600; from += 200) view = applyNetwork(view, { from, lines: lines(from, 200) });
    expect(view.end).toBe(600);
    expect(view.lines).toEqual(lines(600 - NETWORK_HOLD, NETWORK_HOLD));
    expect(view.trimmed).toBe(true);
  });
});

describe("networkReplay", () => {
  test("a late listener gets the held lines as one replace, and nothing when none are held", () => {
    expect(networkReplay(EMPTY_NETWORK)).toBeUndefined();
    const view = applyNetwork(EMPTY_NETWORK, { from: 5, lines: lines(5, 2), replace: true, trimmed: true });
    expect(networkReplay(view)).toEqual({ from: 5, lines: lines(5, 2), replace: true, trimmed: true });
    expect(applyNetwork(EMPTY_NETWORK, networkReplay(view) ?? { from: 0, lines: [] })).toEqual(view);
  });
});

test("a line's time reads in seconds to the millisecond", () => {
  expect(lineTime(1_234_567_000_000)).toBe("1.235 s");
  expect(lineTime(0)).toBe("0.000 s");
});
