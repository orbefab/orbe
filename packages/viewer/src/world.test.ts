import { describe, expect, test } from "vitest";
import type { LiveParam, WorldQuantity } from "./protocol";
import {
  groupParamControls,
  IDLE,
  nearest,
  nextThumb,
  paramControl,
  paramKind,
  paramStops,
  parseParam,
  parseValue,
  shownValue,
  stepValue,
  stops,
  type Thumb,
  type ThumbEvent,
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

describe("parseValue", () => {
  test("takes a number in range and refuses others as orbe set does", () => {
    expect([
      parseValue(light, " 300 "),
      parseValue(light, "0"),
      parseValue(light, "200000"),
      parseValue(light, "dark"),
      parseValue(light, ""),
      parseValue(temperature, "-41"),
    ]).toEqual([
      { ok: true, value: 300 },
      { ok: true, value: 0 },
      { ok: false, why: "light is from 0 to 100000 lx, not 200000" },
      { ok: false, why: "`dark` is not a number; write light in lx, such as 300" },
      { ok: false, why: "`` is not a number; write light in lx, such as 300" },
      { ok: false, why: "temperature is from -40 to 125 degC, not -41" },
    ]);
  });
});

const run = (events: readonly ThumbEvent[], from: Thumb = IDLE) => events.reduce(nextThumb, from);

describe("nextThumb", () => {
  test("a drag sends once, when it settles, and holds the value until a frame follows the reply", () => {
    const moved = run([
      { type: "move", value: 1000 },
      { type: "move", value: 2000 },
      { type: "move", value: 10_000 },
    ]);
    const sent = nextThumb(moved, { type: "settle", frame: 300 });
    const again = nextThumb(sent, { type: "settle", frame: 300 });
    const accepted = nextThumb(again, { type: "replied", value: 10_000, ok: true, frame: 300 });
    const framed = nextThumb(accepted, { type: "frame" });
    expect([sent, again, accepted, framed].map((thumb) => [thumb.kind, shownValue(thumb, 300)])).toEqual([
      ["sending", 10_000],
      ["sending", 10_000],
      ["landing", 10_000],
      ["idle", 300],
    ]);
  });

  test("a frame that already shows the value ends the wait at the reply", () => {
    expect(run([{ type: "send", value: 50, frame: 300 }, { type: "replied", value: 50, ok: true, frame: 50 }])).toEqual(IDLE);
  });

  test("a refused set returns the thumb to the frame", () => {
    expect(run([{ type: "send", value: 50, frame: 300 }, { type: "replied", value: 50, ok: false, frame: 300 }])).toEqual(IDLE);
  });

  test("letting go where the frame already is sends nothing", () => {
    expect(run([{ type: "move", value: 300 }, { type: "settle", frame: 300 }])).toEqual(IDLE);
    expect(run([{ type: "send", value: 300, frame: 300 }])).toEqual(IDLE);
  });

  test("a move while a set waits keeps the new position, and the old reply does not take it back", () => {
    const thumb = run([
      { type: "send", value: 50, frame: 300 },
      { type: "move", value: 1000 },
      { type: "replied", value: 50, ok: true, frame: 300 },
      { type: "frame" },
    ]);
    expect(thumb).toEqual({ kind: "moving", value: 1000 });
  });
  test("a rapid revert back to the frame value while an earlier set is in flight still sends", () => {
    const thumb = run([
      { type: "send", value: 1, frame: 0 },
      { type: "send", value: 0, frame: 0 },
    ]);
    expect(thumb).toEqual({ kind: "sending", value: 0 });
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

  test("takes a number inside its bounds and refuses others as orbe set does", () => {
    expect([parseParam(position, " 0.8 "), parseParam(position, "1"), parseParam(position, "half")]).toEqual([
      { ok: true, value: 0.8 },
      { ok: false, why: "pot1.position is above 0 and below 1, not 1" },
      { ok: false, why: "`half` is not a number; write the param's value, such as 0.5" },
    ]);
  });

  test("sends set with its ref and shows no unit for a fraction", () => {
    const control = paramControl(position);
    expect([control.id, control.kind, control.label, control.part, control.name, control.unit, control.command(0.8)]).toEqual([
      "param-pot1-position",
      "slider",
      "pot1.position",
      "pot1",
      "position",
      "",
      { cmd: "set", ref: "@pot1.position", value: 0.8 },
    ]);
  });

  test("handles inclusive min/max with step snapping and CLI-matching errors", () => {
    const distance: LiveParam = { ref: "@us1.distance", unit: "m", min: 0.02, max: 4, step: 0.01, start: 0.5 };
    const control = paramControl(distance);
    expect([control.kind, control.unit, control.stops[0], control.stops.at(-1), control.stops.length]).toEqual([
      "slider",
      "m",
      0.02,
      4,
      399,
    ]);
    expect([
      parseParam(distance, "0.02"),
      parseParam(distance, "4"),
      parseParam(distance, "0.01"),
      parseParam(distance, "5"),
      parseParam(distance, "0.025"),
    ]).toEqual([
      { ok: true, value: 0.02 },
      { ok: true, value: 4 },
      { ok: false, why: "us1.distance is at least 0.02 m and at most 4 m, not 0.01" },
      { ok: false, why: "us1.distance is at least 0.02 m and at most 4 m, not 5" },
      { ok: false, why: "us1.distance moves in steps of 0.01 m from 0.02 m, not 0.025" },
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
    expect([parseParam(motion, "true"), parseParam(motion, "false"), parseParam(motion, "1")]).toEqual([
      { ok: true, value: 1 },
      { ok: true, value: 0 },
      { ok: false, why: "pir1.motion takes true or false, not `1`" },
    ]);
  });

  test("picks stepper for cumulative detent inputs and clamps at bounds", () => {
    const detents: LiveParam = { ref: "@enc1.detents", unit: "1", min: -10000, max: 10000, step: 1, start: 0 };
    const control = paramControl(detents);
    expect([control.kind, control.unit, control.step, control.stops.length]).toEqual(["stepper", "", 1, 0]);
    expect([
      stepValue(control, 0, 1),
      stepValue(control, 0, -1),
      stepValue(control, 10000, 1),
      stepValue(control, -10000, -1),
    ]).toEqual([1, -1, undefined, undefined]);
    expect(control.command(-3)).toEqual({ cmd: "set", ref: "@enc1.detents", value: -3 });

    // An unbounded numeric param also falls back to a stepper.
    const unbounded: LiveParam = { ref: "@enc2.detents", unit: "1", step: 1, start: 0 };
    const free = paramControl(unbounded);
    expect([paramKind(unbounded), stepValue(free, 500, 1), stepValue(free, -500, -1)]).toEqual(["stepper", 501, -501]);

    // A non-dimensionless integer-step slider (such as deg/s on an IMU gyro) stays a slider.
    const gyro: LiveParam = { ref: "@imu1.gz", unit: "deg/s", min: -250, max: 250, step: 1, start: 0 };
    expect([paramKind(gyro), paramControl(gyro).unit]).toEqual(["slider", "deg/s"]);
  });

  test("groups parts with more than 2 inputs into collapsible panels and leaves 1-2 inputs flat", () => {
    const flat = groupParamControls([
      paramControl({ ref: "@pot1.position", unit: "1", above: 0, below: 1, start: 0.5 }),
      paramControl({ ref: "@joy.x.position", unit: "1", above: 0, below: 1, start: 0.5 }),
      paramControl({ ref: "@joy.y.position", unit: "1", above: 0, below: 1, start: 0.5 }),
      paramControl({ ref: "@pair.distance", unit: "m", min: 0.02, max: 4, step: 0.01, start: 0.5 }),
      paramControl({ ref: "@pair.motion", unit: "", bool: true, start: 0 }),
    ]);
    expect(flat.map((g) => ({ part: g.part, collapsible: g.collapsible, count: g.items.length }))).toEqual([
      { part: "pot1", collapsible: false, count: 1 },
      { part: "joy.x", collapsible: false, count: 1 },
      { part: "joy.y", collapsible: false, count: 1 },
      { part: "pair", collapsible: false, count: 2 },
    ]);

    const mixed = groupParamControls([
      paramControl({ ref: "@us1.distance", unit: "m", min: 0.02, max: 4, step: 0.01, start: 0.5 }),
      paramControl({ ref: "@imu1.ax", unit: "g", min: -16, max: 16, step: 0.01, start: 0 }),
      paramControl({ ref: "@imu1.ay", unit: "g", min: -16, max: 16, step: 0.01, start: 0 }),
      paramControl({ ref: "@imu1.az", unit: "g", min: -16, max: 16, step: 0.01, start: 1 }),
      paramControl({ ref: "@imu1.gx", unit: "deg/s", min: -250, max: 250, step: 0.5, start: 0 }),
      paramControl({ ref: "@imu1.gy", unit: "deg/s", min: -250, max: 250, step: 0.5, start: 0 }),
      paramControl({ ref: "@imu1.gz", unit: "deg/s", min: -250, max: 250, step: 0.5, start: 0 }),
    ]);
    expect(
      mixed.map((g) => ({
        part: g.part,
        collapsible: g.collapsible,
        names: g.items.map((item) => item.control.name),
        indices: g.items.map((item) => item.index),
      }))
    ).toEqual([
      { part: "us1", collapsible: false, names: ["distance"], indices: [0] },
      {
        part: "imu1",
        collapsible: true,
        names: ["ax", "ay", "az", "gx", "gy", "gz"],
        indices: [1, 2, 3, 4, 5, 6],
      },
    ]);
  });
});
