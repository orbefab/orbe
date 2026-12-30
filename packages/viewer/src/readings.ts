// What the cards read. Nothing here works out an electrical value: each reading is a frame's
// field or the reply to the CLI's own `get`, and a field `get` has no value for is missing. The
// one change is a part's sign: see {@link gotField}.

import type { FrameMessage, Ref, Reply, SceneMessage } from "./protocol";
import { instanceAt } from "./refs";
import { formatDegrees, formatValue } from "./world";

/** A value in engineering form, such as `6.78 mA` or `3.34 V`, four significant digits. */
export function fmt(value: number, unit: string): string {
  const size = Math.abs(value);
  const [scale, prefix] =
    size === 0 || size >= 1 ? [1, ""] : size >= 1e-3 ? [1e3, "m"] : size >= 1e-6 ? [1e6, "µ"] : size >= 1e-9 ? [1e9, "n"] : [1e12, "p"];
  const scaled = value * scale;
  const digits = Math.abs(scaled) >= 100 ? 1 : Math.abs(scaled) >= 10 ? 2 : 3;
  return `${scaled.toFixed(digits)} ${prefix}${unit}`;
}

/** The reply to `get <ref>`: what `orbe get --json` prints under `data`, or why there is none. */
export type Got =
  | { readonly ok: true; readonly kind: string; readonly value: unknown }
  | { readonly ok: false; readonly message: string; readonly hint: string };

export function gotOf(reply: Reply): Got {
  if (!reply.ok) return { ok: false, message: reply.error.message, hint: reply.error.hint };
  const data = (reply.data ?? {}) as { kind?: unknown; value?: unknown };
  return { ok: true, kind: typeof data.kind === "string" ? data.kind : "", value: data.value };
}

/** The number a `get` reply holds in `field` as it came, or null. */
function rawField(got: Got | undefined, field: string): number | null {
  if (got === undefined || !got.ok || typeof got.value !== "object" || got.value === null) return null;
  const value = (got.value as Record<string, unknown>)[field];
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/** The number a `get` reply holds in `field`, such as a pin's `v` or a part's `i`, or null.
 *
 * A part's `v` and `i` come as the engine measures them, from its first pin to its second, so a
 * resistor wired the other way round reads -6.78 mA while it plainly conducts. The cards read
 * them from whichever pin is higher instead: when `v` is negative, both `v` and `i` change sign.
 * A part that takes power, such as a resistor or a lit LED, then reads a positive current,
 * flowing in at its higher pin, and one that gives power, such as a source, a negative one. `p`
 * is the same either way. `orbe get` still prints the engine's signs. */
export function gotField(got: Got | undefined, field: string): number | null {
  const value = rawField(got, field);
  if (value === null || got?.ok !== true || got.kind !== "part" || (field !== "v" && field !== "i")) return value;
  return (rawField(got, "v") ?? 0) < 0 ? -value : value;
}

/** What of `got` the cards keep when the refs they read change to `refs`, as a pin filter changes
 * them: each ref still read keeps its last reading until the next round replaces it, so a probe
 * or a pin that stays never blanks, and a ref not read yet has none, which shows as on its way
 * rather than missing. The same map when nothing is dropped. */
export function keepRead(got: ReadonlyMap<Ref, Got>, refs: readonly Ref[]): ReadonlyMap<Ref, Got> {
  const asked = new Set(refs);
  if ([...got.keys()].every((ref) => asked.has(ref))) return got;
  return new Map([...got].filter(([ref]) => asked.has(ref)));
}

/** A part's voltage across, current and power, as `get` names them. */
export const PART_FIELDS = [
  { field: "v", label: "voltage", unit: "V" },
  { field: "i", label: "current", unit: "A" },
  { field: "p", label: "power", unit: "W" },
] as const;

/** What a probe reads: a pin's voltage, else a part's current, else nothing. A part's current
 * reads positive while it takes power, as {@link gotField} says. */
export function probeValue(got: Got | undefined): { readonly field: "v" | "i"; readonly unit: "V" | "A"; readonly value: number } | null {
  if (got === undefined || !got.ok) return null;
  const v = gotField(got, "v");
  if (got.kind === "pin" && v !== null) return { field: "v", unit: "V", value: v };
  const i = gotField(got, "i");
  if (i !== null) return { field: "i", unit: "A", value: i };
  return v === null ? null : { field: "v", unit: "V", value: v };
}

/** A `get` reply as rows of label and text, for a tip that names what is under the pointer. */
export function gotRows(got: Got | undefined): { readonly label: string; readonly text: string; readonly missing?: boolean }[] {
  if (got === undefined) return [{ label: "reading", text: "…" }];
  if (!got.ok) return [{ label: "missing", text: got.message, missing: true }];
  if (got.kind === "pin") {
    const level = (got.value as { level?: unknown } | null)?.level;
    const v = gotField(got, "v");
    return [{ label: "voltage", text: v === null ? "missing" : `${fmt(v, "V")}${typeof level === "string" ? ` (${level})` : ""}`, missing: v === null }];
  }
  if (got.kind === "part") {
    const rows = PART_FIELDS.flatMap(({ field, label, unit }) => {
      const n = gotField(got, field);
      return n === null ? [] : [{ label, text: fmt(n, unit) }];
    });
    return rows.length > 0 ? rows : [{ label: "missing", text: "voltage, current and power", missing: true }];
  }
  if (got.kind === "param" || got.kind === "quantity") {
    return [{ label: "value", text: typeof got.value === "number" ? formatValue(got.value) : String(got.value) }];
  }
  return [{ label: got.kind, text: JSON.stringify(got.value).slice(0, 48) }];
}

export interface FrameReading {
  readonly label: string;
  readonly text: string;
  readonly missing?: boolean;
}

/** What frames carry about `part` and the parts inside it: an LED's current, a board pin's level,
 * a switch, an addressable LED's colour, a servo's angle, a screen's light and each live param.
 * A part with more than three addressable LEDs counts how many are lit. A slot the frame does not
 * carry reads as missing, since off, open, 0 or a param's start would look like a real reading. */
export function frameReadings(scene: SceneMessage, frame: FrameMessage | null, part: Ref): FrameReading[] {
  if (frame === null) return [];
  const within = (ref: string) => ref === part || ref.startsWith(`${part}.`);
  const name = (ref: string, whole: string) => (ref === part ? whole : ref.slice(part.length + 1));
  const out: FrameReading[] = [];
  const push = <T>(label: string, value: T | undefined, text: (value: T) => string) =>
    out.push(value === undefined ? { label, text: "missing", missing: true } : { label, text: text(value) });
  scene.channels.leds.forEach((ref, k) => {
    if (within(ref)) push(`${ref === part ? "" : `${name(ref, "")} `}LED current`, frame.led_a[k], (a) => fmt(a, "A"));
  });
  scene.channels.switches.forEach((ref, k) => {
    if (within(ref)) push(name(ref, "contact"), frame.switches[k], (contact) => (contact === 1 ? "closed" : "open"));
  });
  scene.channels.horns.forEach((ref, k) => {
    if (within(ref)) push(name(ref, "angle"), frame.horn_deg?.[k], (deg) => `${deg.toFixed(1)}°`);
  });
  (scene.channels.screens ?? []).forEach((ref, k) => {
    if (within(ref)) push("screen light", frame.screen_light?.[k], (light) => `${Math.round(light * 100)} %`);
  });
  const pixels = scene.channels.pixels.flatMap((ref, k) => (within(ref) ? [{ ref, rgb: frame.pixel_rgb[k] }] : []));
  if (pixels.length > 3) {
    const lit = pixels.filter(({ rgb }) => rgb?.some((channel) => channel > 0)).length;
    push("pixels", pixels.some(({ rgb }) => rgb === undefined) ? undefined : lit, (count) => `${count} of ${pixels.length} lit`);
  } else {
    for (const { ref, rgb } of pixels) push(name(ref, "colour"), rgb, (shown) => `rgb(${shown.join(", ")})`);
  }
  (scene.params ?? []).forEach((param, k) => {
    if (!within(param.ref)) return;
    const unit = param.unit === "1" || param.bool === true ? "" : ` ${param.unit}`;
    push(name(param.ref, param.ref), frame.params?.[k], (value) => {
      if (param.bool === true) return String(value !== 0);
      return param.unit === "deg" ? formatDegrees(value) : `${formatValue(value)}${unit}`;
    });
  });
  return out;
}

/** The most pins a card lists and reads at once. A part with more, such as a 42-pin board or a
 * breadboard's holes, shows a filter, and the pins that match it. */
export const PIN_ROWS = 24;

/** The pins of the part at `part`, by its labels when it has any, such as a board's `D2`, in
 * natural order. */
export function pinsOf(scene: SceneMessage, part: Ref): string[] {
  const placed = instanceAt(scene, part.slice(1).split("."));
  if (placed === undefined) return [];
  const labels = Object.keys(placed.part.labels);
  return (labels.length > 0 ? labels : Object.keys(placed.part.leads)).sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
}

/** The pins of `pins` that `filter` names, at most {@link PIN_ROWS}, and how many more match.
 * Case does not count. A pin named exactly comes first, then those that start with the filter,
 * then those that hold it, each in natural order: `GPIO4` finds GPIO4 before GPIO40. */
export function findPins(pins: readonly string[], filter: string): { readonly shown: string[]; readonly more: number } {
  const want = filter.trim().toLowerCase();
  const rank = (pin: string) => {
    const name = pin.toLowerCase();
    return name === want ? 0 : name.startsWith(want) ? 1 : name.includes(want) ? 2 : 3;
  };
  const matches = want === "" ? [...pins] : pins.filter((pin) => rank(pin) < 3).sort((a, b) => rank(a) - rank(b));
  return { shown: matches.slice(0, PIN_ROWS), more: Math.max(0, matches.length - PIN_ROWS) };
}

/** The pins a probe on `ref` offers in place of its own reading: the part's pins when `ref` is a
 * part that read and holds no single value, such as a trimmer's `a`, `wiper` and `b`. None for a
 * pin, a part with a value or a read still on its way. */
export function pinsToOffer(scene: SceneMessage, ref: Ref, got: Got | undefined): string[] {
  if (got === undefined || probeValue(got) !== null) return [];
  return pinsOf(scene, ref);
}

/** The probes in `list` whose part `has` still holds, the same list when that is all of them. */
export function keepProbes(list: readonly Probe[], has: (ref: Ref) => boolean): readonly Probe[] {
  return list.every((probe) => has(probe.ref)) ? list : list.filter((probe) => has(probe.ref));
}

/** How many reads a trace keeps. */
export const TRACE_READS = 300;

/** The last {@link TRACE_READS} values of each traced field, kept as replies arrive. */
export class Traces {
  private readonly lines = new Map<string, number[]>();

  push(key: string, value: number): void {
    const line = this.lines.get(key) ?? [];
    line.push(value);
    if (line.length > TRACE_READS) line.splice(0, line.length - TRACE_READS);
    this.lines.set(key, line);
  }

  get(key: string): readonly number[] {
    return this.lines.get(key) ?? [];
  }

  /** Drops every line whose key is not in `keep`. */
  keep(keep: ReadonlySet<string>): void {
    for (const key of this.lines.keys()) if (!keep.has(key)) this.lines.delete(key);
  }
}

/** A trace's low to high, "steady" when it never moved, or empty before two reads. */
export function rangeText(trace: readonly number[], unit: string): string {
  if (trace.length < 2) return "";
  const low = fmt(Math.min(...trace), unit);
  const high = fmt(Math.max(...trace), unit);
  return low === high ? "steady" : `${low} to ${high}`;
}

/** A pinned probe: what it reads, and where on the board it was pinned, in world mm, when a click
 * pinned it. A probe pinned from a pin row has no point, and its marker sits on its part. */
export interface Probe {
  readonly ref: Ref;
  readonly at?: readonly [number, number, number];
}

export const PROBE_COLOURS = ["#22c3e6", "#f2b84b", "#c77dff", "#5fd38d", "#ff7aa2", "#9ad0ff"] as const;

/** A box on the stage, in CSS px. */
export interface Box {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

/** How far down each label in `boxes` moves, in CSS px, so no two overlap. Labels go from the
 * top, each below the ones it would cover, with `gap` between. A label that overlaps none stays. */
export function unstack(boxes: readonly Box[], gap = 2): number[] {
  const order = boxes.map((_, k) => k).sort((a, b) => (boxes[a]?.y ?? 0) - (boxes[b]?.y ?? 0) || a - b);
  const placed: Box[] = [];
  const down = boxes.map(() => 0);
  for (const k of order) {
    const box = boxes[k];
    if (box === undefined) continue;
    let y = box.y;
    for (let moved = true; moved; ) {
      moved = false;
      for (const other of placed) {
        const overlaps = box.x < other.x + other.width && other.x < box.x + box.width && y < other.y + other.height + gap && other.y < y + box.height + gap;
        if (overlaps) {
          y = other.y + other.height + gap;
          moved = true;
        }
      }
    }
    down[k] = y - box.y;
    placed.push({ ...box, y });
  }
  return down;
}

/** The probes saved as `text`, dropping anything that is not one. */
export function readProbes(text: string | null): Probe[] {
  try {
    const saved: unknown = JSON.parse(text ?? "[]");
    if (!Array.isArray(saved)) return [];
    return saved.flatMap((each: unknown): Probe[] => {
      const probe = each as { ref?: unknown; at?: unknown };
      if (typeof probe?.ref !== "string" || !probe.ref.startsWith("@")) return [];
      const at = Array.isArray(probe.at) && probe.at.length === 3 && probe.at.every((n) => typeof n === "number") ? (probe.at as [number, number, number]) : undefined;
      return [at === undefined ? { ref: probe.ref as Ref } : { ref: probe.ref as Ref, at }];
    });
  } catch {
    return [];
  }
}

/** `list` with the probe on `from` moved to `to`, in its place, keeping where it was pinned.
 * When `to` is pinned already, the probe on `from` goes. */
export function repinProbe(list: readonly Probe[], from: Ref, to: Ref): Probe[] {
  if (list.some((each) => each.ref === to)) return list.filter((each) => each.ref !== from);
  return list.map((each) => (each.ref === from ? { ...each, ref: to } : each));
}

/** `list` with `probe` pinned: in its place when it is pinned already, else last, keeping at most
 * one probe a colour by dropping the oldest. */
export function pinProbe(list: readonly Probe[], probe: Probe): Probe[] {
  if (list.some((each) => each.ref === probe.ref)) return list.map((each) => (each.ref === probe.ref ? probe : each));
  return [...list, probe].slice(-PROBE_COLOURS.length);
}
