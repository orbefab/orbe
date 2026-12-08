import { expect, test } from "vitest";
import type { FrameMessage, Reply, SceneMessage } from "./protocol";
import { fmt, frameReadings, gotField, gotOf, gotRows, pinProbe, probeValue, rangeText, readProbes, Traces, TRACE_READS } from "./readings";

const reply = (data: unknown): Reply => ({ ok: true, data, session: "s", state: "paused", t_ps: 0 });

test("values read in engineering form, as the CLI's readings do", () => {
  expect(fmt(0.00678, "A")).toBe("6.780 mA");
  expect(fmt(3.315, "V")).toBe("3.315 V");
  expect(fmt(76.79e-6, "A")).toBe("76.79 µA");
  expect(fmt(169e-3, "V")).toBe("169.0 mV");
  expect(fmt(0, "V")).toBe("0.000 V");
  expect(fmt(-0.0025, "A")).toBe("-2.500 mA");
});

test("a pin reads its voltage, a part its current, and a refusal or a part with neither is missing", () => {
  const pin = gotOf(reply({ kind: "pin", value: { level: "high", v: 3.34 } }));
  expect(probeValue(pin)).toEqual({ field: "v", unit: "V", value: 3.34 });
  expect(gotRows(pin)).toEqual([{ label: "voltage", text: "3.340 V (high)", missing: false }]);
  const part = gotOf(reply({ kind: "part", value: { i: 0.00678, v: 1.85, p: 0.0125, state: "lit" } }));
  expect(probeValue(part)).toEqual({ field: "i", unit: "A", value: 0.00678 });
  expect(gotField(part, "p")).toBe(0.0125);
  const knob = gotOf(reply({ kind: "part", value: { state: "on" } }));
  expect(probeValue(knob)).toBeNull();
  expect(gotRows(knob)[0]?.missing).toBe(true);
  const refused = gotOf({ ok: false, error: { code: "unknown_ref", message: "no @nope", hint: "" }, session: "s", state: "paused", t_ps: 0 });
  expect({ field: gotField(refused, "v"), rows: gotRows(refused) }).toEqual({ field: null, rows: [{ label: "missing", text: "no @nope", missing: true }] });
});

test("frames give a part's LED current, its params, and a count of its lit pixels", () => {
  const scene = {
    channels: { leds: ["@led1"], pins: [], switches: [], horns: [], pixels: ["@knob.px1", "@knob.px2", "@knob.px3", "@knob.px4"] },
    params: [{ ref: "@knob.detents", start: 0, unit: "1" }],
  } as unknown as SceneMessage;
  const frame = { led_a: [0.00678], pixel_rgb: [[255, 0, 0], [0, 0, 0], [0, 0, 0], [0, 9, 0]], params: [5] } as unknown as FrameMessage;
  expect(frameReadings(scene, frame, "@led1")).toEqual([{ label: "LED current", text: "6.780 mA" }]);
  expect(frameReadings(scene, frame, "@knob")).toEqual([
    { label: "pixels", text: "2 of 4 lit" },
    { label: "detents", text: "5" },
  ]);
  expect(frameReadings(scene, null, "@knob")).toEqual([]);
});

test("a trace keeps its last reads and says its low to high", () => {
  const traces = new Traces();
  for (let k = 0; k < TRACE_READS + 5; k += 1) traces.push("@ldr#v", k);
  expect(traces.get("@ldr#v").length).toBe(TRACE_READS);
  expect(traces.get("@ldr#v")[0]).toBe(5);
  expect(rangeText([2.524, 0.169], "V")).toBe("169.0 mV to 2.524 V");
  expect(rangeText([1, 1], "V")).toBe("steady");
  expect(rangeText([1], "V")).toBe("");
  traces.keep(new Set());
  expect(traces.get("@ldr#v")).toEqual([]);
});

test("probes keep their colour when pinned again, drop the oldest past six, and read back only probes", () => {
  let list = pinProbe([], { ref: "@ldr.b", at: [1, 2, 3] });
  list = pinProbe(list, { ref: "@led1" });
  list = pinProbe(list, { ref: "@ldr.b" });
  expect(list.map((probe) => probe.ref)).toEqual(["@ldr.b", "@led1"]);
  for (const ref of ["@a", "@b", "@c", "@d", "@e"] as const) list = pinProbe(list, { ref });
  expect(list.map((probe) => probe.ref)).toEqual(["@led1", "@a", "@b", "@c", "@d", "@e"]);
  expect(readProbes(JSON.stringify([{ ref: "@ldr.b", at: [1, 2, 3] }, { ref: "ldr" }, 7, { ref: "@x", at: [1] }]))).toEqual([
    { ref: "@ldr.b", at: [1, 2, 3] },
    { ref: "@x" },
  ]);
  expect(readProbes("{")).toEqual([]);
});
