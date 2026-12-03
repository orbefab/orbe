import { describe, expect, test } from "vitest";
import { SpeedMeter } from "./speed";

const TICK_PS = 16_000_000_000;

/** Feeds `meter` one playing frame per entry of `walls`, each the wall milliseconds that tick
 * took and each advancing one 16 ms tick, and returns the last label. */
function play(meter: SpeedMeter, walls: number[], at = { wall: 0, t_ps: 0 }): string | null {
  let label: string | null = null;
  for (const wall of walls) {
    at.wall += wall;
    at.t_ps += TICK_PS;
    label = meter.read("playing", at.t_ps, at.wall);
  }
  return label;
}

describe("SpeedMeter", () => {
  test("reads simulated time over wall time, not the latest tick's ratio", () => {
    // Two quick ticks then a slow one, ending on a quick tick whose own ratio is 1. The run is
    // 0.48x.
    const meter = new SpeedMeter();
    const walls = Array.from({ length: 91 }, (_, i) => (i % 3 === 2 ? 68 : 16));
    expect(play(meter, walls)).toBe("0.48x");
  });

  test("shows nothing until a reading spans a second, then the rate since play began", () => {
    const meter = new SpeedMeter();
    const at = { wall: 0, t_ps: 0 };
    expect(meter.read("playing", 0, 0)).toBeNull();
    expect(play(meter, Array(30).fill(32), at)).toBeNull();
    expect(play(meter, Array(2).fill(32), at)).toBe("0.50x");
  });

  test("follows the last two seconds of wall time", () => {
    const meter = new SpeedMeter();
    const at = { wall: 0, t_ps: 0 };
    expect(play(meter, Array(300).fill(160), at)).toBe("0.10x");
    expect(play(meter, Array(130).fill(32), at)).toBe("0.50x");
  });

  test("spans frames that arrive seconds apart", () => {
    const meter = new SpeedMeter();
    expect(play(meter, Array(5).fill(3200))).toBe("<0.01x");
    expect(play(new SpeedMeter(), Array(5).fill(1600))).toBe("0.01x");
  });

  test("hides at real time and does not flicker near it", () => {
    const meter = new SpeedMeter();
    const at = { wall: 0, t_ps: 0 };
    expect(play(meter, Array(200).fill(16), at)).toBeNull();
    // 0.992x: still hidden, it has not fallen below 0.99x.
    expect(play(meter, Array(200).fill(16 / 0.992), at)).toBeNull();
    expect(play(meter, Array(200).fill(16 / 0.98), at)).toBe("0.98x");
    // 0.992x again: shown, it has not reached 1.00x.
    expect(play(meter, Array(200).fill(16 / 0.992), at)).toBe("0.99x");
    expect(play(meter, Array(200).fill(16), at)).toBeNull();
  });

  test("any other state hides it and starts the reading over", () => {
    for (const state of ["paused", "stopped", "faulted", "stepping"] as const) {
      const meter = new SpeedMeter();
      const at = { wall: 0, t_ps: 0 };
      expect(play(meter, Array(100).fill(64), at)).toBe("0.25x");
      expect(meter.read(state, at.t_ps, at.wall + 5000)).toBeNull();
      // Play resumes at real time: the slow stretch before the pause no longer counts.
      at.wall += 5000;
      expect(play(meter, Array(100).fill(16), at)).toBeNull();
    }
  });

  test("time going back starts the reading over", () => {
    const meter = new SpeedMeter();
    expect(play(meter, Array(100).fill(64))).toBe("0.25x");
    expect(meter.read("playing", 0, 10_000)).toBeNull();
  });

  test("ignores a non-finite time", () => {
    const meter = new SpeedMeter();
    expect(meter.read("playing", Number.NaN, 0)).toBeNull();
    expect(play(meter, Array(100).fill(64))).toBe("0.25x");
  });
});
