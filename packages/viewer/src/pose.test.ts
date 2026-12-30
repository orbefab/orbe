import { Color, MeshStandardMaterial, Object3D, Vector3 } from "three";
import { describe, expect, it } from "vitest";
import type { DrawnScene } from "./draw";
import { changes, poseFrame } from "./pose";
import type { FrameMessage, ScreenImage } from "./protocol";

const FULL_A = 0.01;

/** A scene with one LED lit by its current and one screen. */
function scene(): DrawnScene {
  const material = new MeshStandardMaterial();
  return {
    glows: [{ by: { kind: "current", channel: 0, full: FULL_A }, material, base: new Color(1, 0, 0) }],
    screens: [{ materials: [], channel: 0, shown: undefined, texture: undefined }],
    slides: [],
    sliders: [],
    turns: [],
    diffused: [],
  } as unknown as DrawnScene;
}

const FRAME: FrameMessage = { type: "frame", seq: 1, t_ps: 0, state: "playing", diagnostics: 0, led_a: [0.005], pins: [0], pixel_rgb: [], switches: [0] };

/** Whether `next` asks for a draw once `scene()` shows `FRAME`. */
function asks(next: Partial<FrameMessage>, screens: (ScreenImage | undefined)[] = []): boolean {
  const built = scene();
  const peaks: number[] = [];
  poseFrame(built, FRAME, peaks, []);
  const live = { ...FRAME, seq: 2, ...next };
  return changes(built, FRAME, live, land(peaks, live), screens);
}

/** `peaks` once `live` arrived, as the page keeps them between two drawn frames. */
function land(peaks: number[], live: FrameMessage): number[] {
  for (const [channel, amps] of live.led_a.entries()) peaks[channel] = Math.max(peaks[channel] ?? 0, amps);
  return peaks;
}

describe("changes", () => {
  it("asks for no draw when only the time and what the cards read moved", () => {
    expect(asks({ t_ps: 16e9, ratio: 1, pins: [1], diagnostics: 1, world: [50], serial: [], warning: { ref: "@led1", message: "at 2 ms", count: 1 } as never })).toBe(false);
  });

  it("asks for a draw for whatever a hand, a motor or a panel shows", () => {
    expect(asks({ switches: [1] })).toBe(true);
    expect(asks({ params: [0.5] })).toBe(true);
    expect(asks({ horn_deg: [90] })).toBe(true);
    expect(asks({ pixel_rgb: [[1, 0, 0]] })).toBe(true);
    expect(asks({ screen_light: [0.5] })).toBe(true);
    expect(asks({}, [{ width: 1, height: 1, rgba: "AAAA/w==", lit: false }])).toBe(true);
  });

  it("asks for a draw for a glass that shows something else, and not for the same one sent again", () => {
    const glass: ScreenImage = { width: 1, height: 1, rgba: "AAAA/w==", lit: false };
    const built = scene();
    built.screens[0]!.shown = glass;
    const shows = (next: ScreenImage) => changes(built, FRAME, FRAME, [], [next]);
    poseFrame(built, FRAME, [], []);
    expect(shows({ ...glass })).toBe(false);
    expect(shows({ ...glass, rgba: "////AA==" })).toBe(true);
  });

  it("asks for a draw for a field it does not know", () => {
    expect(asks({ smoke: 1 } as Partial<FrameMessage>)).toBe(true);
  });

  it("lets an LED's noise pass while the session plays, and shows its exact light once it stands", () => {
    expect(asks({ led_a: [0.00501] })).toBe(false);
    expect(asks({ led_a: [0.0051] })).toBe(true);
    const built = scene();
    poseFrame(built, FRAME, [], []);
    const paused: FrameMessage = { ...FRAME, state: "paused" };
    expect(changes(built, paused, { ...paused, led_a: [0.00501] }, [0.00501], [])).toBe(true);
  });

  it("draws an LED's slow fade that no single frame would, and stops at rest", () => {
    const built = scene();
    const peaks: number[] = [];
    let drawn = FRAME;
    let draws = 0;
    poseFrame(built, drawn, peaks, []);
    for (let seq = 2; seq < 502; seq += 1) {
      const live = { ...FRAME, seq, led_a: [0.005 + seq * 1e-5] };
      if (!changes(built, drawn, live, land(peaks, live), [])) continue;
      poseFrame(built, live, peaks, []);
      drawn = live;
      draws += 1;
    }
    expect(draws).toBeGreaterThan(100);
    expect(built.glows[0]?.material.emissiveIntensity).toBeCloseTo(1.002, 1);
    expect(changes(built, drawn, drawn, peaks, [])).toBe(false);
  });

  it("draws an LED's pulse once at its peak and then as it is", () => {
    const built = scene();
    const dark: FrameMessage = { ...FRAME, led_a: [0] };
    const peaks = [0.005];
    poseFrame(built, dark, peaks, []);
    expect(built.glows[0]?.material.emissiveIntensity).toBe(0.5);
    expect(changes(built, dark, dark, peaks, [])).toBe(true);
    poseFrame(built, dark, peaks, []);
    expect(changes(built, dark, dark, peaks, [])).toBe(false);
  });

  it("draws an LED dark that goes out from a steady light", () => {
    const built = scene();
    const peaks: number[] = [];
    poseFrame(built, FRAME, peaks, []);
    let drawn = FRAME;
    for (let seq = 2; seq < 6; seq += 1) {
      const live = { ...FRAME, seq, led_a: [0] };
      land(peaks, live);
      while (changes(built, drawn, live, peaks, [])) {
        poseFrame(built, live, peaks, []);
        drawn = live;
      }
    }
    expect(built.glows[0]?.material.emissiveIntensity).toBe(0);
  });
});

describe("poseFrame", () => {
  it("draws an LED body that shows its plates solid while it is lit", () => {
    const material = new MeshStandardMaterial({ transparent: true, opacity: 0.72, depthWrite: false });
    const built = { ...scene(), screens: [], glows: [{ by: { kind: "current", channel: 0, full: FULL_A }, material, base: new Color(1, 0, 0), clear: 0.72 }] } as unknown as DrawnScene;
    poseFrame(built, FRAME, [], []);
    expect([material.opacity, material.depthWrite]).toEqual([1, true]);
    poseFrame(built, null, [], []);
    expect([material.opacity, material.depthWrite]).toEqual([0.72, false]);
  });

  it("puts a slide switch's knob at the end its param names, and a move asks for a draw", () => {
    const node = new Object3D();
    const knob = { node, rest: new Vector3(5, 0, 0), delta: new Vector3(2, 0, 0), channel: 0, min: 1, max: 3, value: 1 };
    const built = { ...scene(), sliders: [knob] } as unknown as DrawnScene;
    const x = (live: FrameMessage | null) => {
      poseFrame(built, live, [], []);
      return node.position.x;
    };
    expect(x(null)).toBe(4);
    const one = { ...FRAME, params: [1] };
    const three = { ...FRAME, params: [3] };
    expect(x(one)).toBe(4);
    expect(changes(built, one, three, [0.005], [])).toBe(true);
    expect(x(three)).toBe(6);
  });
});
