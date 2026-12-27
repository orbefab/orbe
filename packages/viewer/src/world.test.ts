import { describe, expect, test } from "vitest";
import type { LiveParam, WorldQuantity } from "./protocol";
import {
  nearest,
  paramControl,
  paramKind,
  paramStops,
  stops,
} from "./world";

const light: WorldQuantity = { name: "light", unit: "lx", min: 0, max: 100_000, start: 300, scale: { kind: "log" } };
const temperature: WorldQuantity = { name: "temperature", unit: "degC", min: -40, max: 125, start: 25, scale: { kind: "linear", step: 0.5 } };
const humidity: WorldQuantity = { name: "humidity", unit: "%RH", min: 0, max: 100, start: 50, scale: { kind: "linear", step: 1 } };

describe("stops", () => {
  test("light steps through round values from 0 to 100000 lx", () => {
    expect(stops(light)).toEqual([
      0, 1, 2, 3, 5, 10, 20, 30, 50, 100, 200, 300, 500, 1000, 2000, 3000, 5000, 10_000, 20_000, 30_000, 50_000, 100_000,
    ]);
  });

  test("temperature steps by 0.5 degC and humidity by 1 %RH, ends included", () => {
    const degrees = stops(temperature);
    expect({ count: degrees.length, first: degrees.slice(0, 3), around: degrees.slice(80, 83), last: degrees.at(-1) }).toEqual({
      count: 331,
      first: [-40, -39.5, -39],
      around: [0, 0.5, 1],
      last: 125,
    });
    expect(stops(humidity)).toEqual(Array.from({ length: 101 }, (_, k) => k));
  });

  test("the value a scene starts at is a stop when it is not round", () => {
    expect(stops({ ...light, start: 750 })).toContain(750);
    expect(stops({ ...temperature, start: 21.3 })).toContain(21.3);
  });

  test("a value between stops sits on the nearest", () => {
    const values = stops(light);
    expect([values[nearest(values, 300)], values[nearest(values, 760)], values[nearest(values, 0.2)]]).toEqual([300, 1000, 0]);
  });
});

describe("a live param", () => {
  const position: LiveParam = { ref: "@pot1.position", unit: "1", above: 0, below: 1, start: 0.5 };

  test("steps by a hundredth of its range inside its bounds, and keeps the value it starts at", () => {
    const values = paramStops(position);
    expect({ count: values.length, first: values.slice(0, 2), last: values.at(-1) }).toEqual({
      count: 99,
      first: [0.01, 0.02],
      last: 0.99,
    });
    expect(paramStops({ ...position, start: 0.333 })).toContain(0.333);
  });

  test("sends set with its ref", () => {
    const control = paramControl(position);
    expect([
      control.id,
      control.kind,
      control.label,
      control.part,
      control.name,
      control.unit,
      control.command(0.8),
    ]).toEqual([
      "param-pot1-position",
      "slider",
      "pot1.position",
      "pot1",
      "position",
      "",
      { cmd: "set", ref: "@pot1.position", value: 0.8 },
    ]);
  });

  test("handles inclusive min/max with step snapping", () => {
    const distance: LiveParam = { ref: "@us1.distance", unit: "m", min: 0.02, max: 4, step: 0.01, start: 0.5 };
    const control = paramControl(distance);
    expect([control.kind, control.unit, control.stops[0], control.stops.at(-1), control.stops.length]).toEqual([
      "slider",
      "m",
      0.02,
      4,
      399,
    ]);

    // An inclusive slider without an explicit step still reaches its inclusive max.
    const uneven: LiveParam = { ref: "@s1.gain", unit: "g", min: 0, max: 0.3335, start: 0.1 };
    const unevenStops = paramStops(uneven);
    expect([unevenStops[0], unevenStops.at(-1)]).toEqual([0, 0.3335]);
  });

  test("picks toggle for bool params and sends true/false", () => {
    const motion: LiveParam = { ref: "@pir1.motion", unit: "", bool: true, start: 0 };
    const control = paramControl(motion);
    expect([control.kind, control.unit, control.command(1), control.command(0)]).toEqual([
      "toggle",
      "",
      { cmd: "set", ref: "@pir1.motion", value: true },
      { cmd: "set", ref: "@pir1.motion", value: false },
    ]);
    expect(paramStops(motion)).toEqual([0, 1]);
  });

  test("picks stepper for cumulative detent inputs", () => {
    const detents: LiveParam = { ref: "@enc1.detents", unit: "1", min: -10000, max: 10000, step: 1, start: 0 };
    const control = paramControl(detents);
    expect([control.kind, control.unit, control.step, control.stops.length]).toEqual(["stepper", "", 1, 0]);
    expect(control.command(-3)).toEqual({ cmd: "set", ref: "@enc1.detents", value: -3 });

    // An unbounded numeric param also falls back to a stepper.
    const unbounded: LiveParam = { ref: "@enc2.detents", unit: "1", step: 1, start: 0 };
    expect(paramKind(unbounded)).toBe("stepper");

    // A non-dimensionless integer-step slider (such as deg/s on an IMU gyro) stays a slider.
    const gyro: LiveParam = { ref: "@imu1.gz", unit: "deg/s", min: -250, max: 250, step: 1, start: 0 };
    expect([paramKind(gyro), paramControl(gyro).unit]).toEqual(["slider", "deg/s"]);
  });
});
