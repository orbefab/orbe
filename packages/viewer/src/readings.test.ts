import { expect, test } from "vitest";
import type { FrameMessage, Ref, Reply, SceneMessage } from "./protocol";
import { findPins, fmt, frameReadings, type Got, gotField, gotOf, gotRows, keepProbes, keepRead, PIN_ROWS, pinProbe, pinsOf, pinsToOffer, probeValue, rangeText, readProbes, repinProbe, Traces, TRACE_READS, unstack } from "./readings";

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

test("a part's voltage and current read from its higher pin, so a part that takes power reads a positive current", () => {
  // A 220 ohm resistor whose first pin `a` is the lower end: the engine reads -6.78 mA and -1.49 V.
  const backwards = gotOf(reply({ kind: "part", value: { i: -0.00678, v: -1.4916, p: 0.010113 } }));
  expect(gotField(backwards, "i")).toBe(0.00678);
  expect(gotField(backwards, "v")).toBe(1.4916);
  expect(gotField(backwards, "p")).toBe(0.010113);
  expect(probeValue(backwards)).toEqual({ field: "i", unit: "A", value: 0.00678 });
  expect(gotRows(backwards).map((row) => row.text)).toEqual(["1.492 V", "6.780 mA", "10.11 mW"]);
  // A source gives power, so its current stays negative.
  const source = gotOf(reply({ kind: "part", value: { i: -0.01, v: 5, p: -0.05 } }));
  expect(gotField(source, "i")).toBe(-0.01);
  // A pin's voltage keeps its sign.
  expect(gotField(gotOf(reply({ kind: "pin", value: { v: -0.2 } })), "v")).toBe(-0.2);
});

test("a probe on a part with no single reading offers the part's pins, and one takes its place", () => {
  const scene = {
    instances: [{ name: "trim", part: "trimmer", children: [] }, { name: "rled", part: "resistor", children: [] }],
    parts: { trimmer: { leads: { a: [1], wiper: [2], b: [3] }, labels: {} }, resistor: { leads: { a: [1], b: [2] }, labels: {} } },
  } as unknown as SceneMessage;
  const none = gotOf({ ok: false, error: { code: "no_reading", message: "`trim` has no reading of its own", hint: "" }, session: "s", state: "paused", t_ps: 0 });
  expect(pinsToOffer(scene, "@trim", none)).toEqual(["a", "b", "wiper"]);
  expect(pinsToOffer(scene, "@trim", undefined)).toEqual([]);
  expect(pinsToOffer(scene, "@trim.wiper", none)).toEqual([]);
  expect(pinsToOffer(scene, "@rled", gotOf(reply({ kind: "part", value: { i: 0.001, v: 1 } })))).toEqual([]);
  const list = [{ ref: "@rled" as const }, { ref: "@trim" as const, at: [1, 2, 3] as const }];
  expect(repinProbe(list, "@trim", "@trim.wiper")).toEqual([{ ref: "@rled" }, { ref: "@trim.wiper", at: [1, 2, 3] }]);
  expect(repinProbe([...list, { ref: "@trim.wiper" }], "@trim", "@trim.wiper")).toEqual([{ ref: "@rled" }, { ref: "@trim.wiper" }]);
});

test("probe labels that would overlap move down below each other, and the rest stay", () => {
  const label = (x: number, y: number) => ({ x, y, width: 100, height: 20 });
  expect(unstack([label(0, 10), label(40, 15), label(300, 12), label(50, 0)])).toEqual([12, 29, 0, 0]);
  expect(unstack([label(0, 0), label(0, 100)])).toEqual([0, 0]);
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

test("a slot a frame does not carry reads as missing, not as off, open, dark or the param's start", () => {
  const scene = {
    channels: { leds: ["@led1"], pins: [], switches: ["@sw1"], horns: ["@servo"], screens: ["@oled"], pixels: ["@px1", "@ring.px1", "@ring.px2", "@ring.px3", "@ring.px4"] },
    params: [{ ref: "@knob.position", start: 0.5, unit: "1" }],
  } as unknown as SceneMessage;
  const short = { led_a: [], switches: [], pixel_rgb: [[255, 0, 0]] } as unknown as FrameMessage;
  const missing = (label: string) => ({ label, text: "missing", missing: true });
  expect(frameReadings(scene, short, "@led1")).toEqual([missing("LED current")]);
  expect(frameReadings(scene, short, "@sw1")).toEqual([missing("contact")]);
  expect(frameReadings(scene, short, "@servo")).toEqual([missing("angle")]);
  expect(frameReadings(scene, short, "@oled")).toEqual([missing("screen light")]);
  expect(frameReadings(scene, short, "@px1")).toEqual([{ label: "colour", text: "rgb(255, 0, 0)" }]);
  expect(frameReadings(scene, short, "@ring")).toEqual([missing("pixels")]);
  expect(frameReadings(scene, short, "@knob")).toEqual([missing("position")]);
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

test("a board with 42 pins lists them all, a filter finds one, and a probe on the board offers them", () => {
  // The ESP32-S3-DevKitC-1's labels: 42 pins, more than a card lists at once.
  const labels = [
    ...["3V3", "3V3_2", "RST", "5V", "GND", "GND_2", "GND_3", "GND_4", "TX", "RX"],
    ...Array.from({ length: 32 }, (_, k) => `GPIO${[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 35, 36, 37, 38, 39, 40, 41, 42, 45, 46][k]}`),
  ];
  const scene = {
    instances: [{ name: "board", part: "devkitc", children: [] }],
    parts: { devkitc: { leads: {}, labels: Object.fromEntries(labels.map((label) => [label, []])) } },
  } as unknown as SceneMessage;
  const pins = pinsOf(scene, "@board");
  expect(pins).toHaveLength(42);
  expect(pins.slice(0, 4)).toEqual(["3V3", "3V3_2", "5V", "GND"]);
  const all = findPins(pins, "");
  expect({ shown: all.shown.length, more: all.more }).toEqual({ shown: PIN_ROWS, more: 42 - PIN_ROWS });
  expect(findPins(pins, "gpio4")).toEqual({ shown: ["GPIO4", "GPIO40", "GPIO41", "GPIO42", "GPIO45", "GPIO46"], more: 0 });
  expect(findPins(pins, "  RX ")).toEqual({ shown: ["RX"], more: 0 });
  expect(findPins(pins, "nope")).toEqual({ shown: [], more: 0 });
  const none = gotOf({ ok: false, error: { code: "no_reading", message: "`board` has no reading of its own", hint: "" }, session: "s", state: "paused", t_ps: 0 });
  expect(pinsToOffer(scene, "@board", none)).toHaveLength(42);
});

test("a new scene keeps the probes whose part it still has, at any depth", () => {
  const list = [{ ref: "@rled" as const }, { ref: "@ldr" as const }, { ref: "@trim.wiper" as const }, { ref: "@nano.icsp.MISO" as const }];
  const has = (ref: string) => ref !== "@ldr";
  expect(keepProbes(list, has)).toEqual([{ ref: "@rled" }, { ref: "@trim.wiper" }, { ref: "@nano.icsp.MISO" }]);
  const all = (_ref: string) => true;
  expect(keepProbes(list, all)).toBe(list);
});

test("a pin filter that changes the refs read keeps each reading still asked for, and drops the rest", () => {
  const pin = (v: number): Got => ({ ok: true, kind: "pin", value: { v } });
  const read = new Map<Ref, Got>([
    ["@board", { ok: true, kind: "part", value: {} }],
    ["@board.GPIO0", pin(0)],
    ["@board.GPIO4", pin(0.4676)],
    ["@r1", { ok: true, kind: "part", value: { v: 9.943e-6, i: 45.19e-9, p: 0.449e-12 } }],
  ]);
  // Typing `GPIO4` swaps the listed pins for GPIO4 and GPIO40 to GPIO48, while @r1 stays pinned.
  const asked: Ref[] = ["@board", "@board.GPIO4", ...[0, 1, 2, 3, 4, 5, 6, 7, 8].map((k) => `@board.GPIO4${k}` as Ref), "@r1"];
  const kept = keepRead(read, asked);
  expect([...kept.keys()]).toEqual(["@board", "@board.GPIO4", "@r1"]);
  expect(kept.get("@r1")).toBe(read.get("@r1"));
  // A pin never read yet has no reading, so it shows as on its way rather than missing.
  expect(kept.get("@board.GPIO40")).toBeUndefined();
  // Nothing dropped keeps the same map, so nothing redraws.
  expect(keepRead(read, [...read.keys(), "@led1"])).toBe(read);
});
