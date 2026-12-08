// What the cards read. Nothing here works out an electrical value: each reading is a frame's
// field or the reply to the CLI's own `get`, and a field `get` has no value for is missing.

import type { FrameMessage, Ref, Reply, SceneMessage } from "./protocol";
import { instanceAt } from "./refs";
import { formatValue } from "./world";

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

/** The number a `get` reply holds in `field`, such as a pin's `v` or a part's `i`, or null. */
export function gotField(got: Got | undefined, field: string): number | null {
  if (got === undefined || !got.ok || typeof got.value !== "object" || got.value === null) return null;
  const value = (got.value as Record<string, unknown>)[field];
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/** A part's voltage across, current and power, as `get` names them. */
export const PART_FIELDS = [
  { field: "v", label: "voltage", unit: "V" },
  { field: "i", label: "current", unit: "A" },
  { field: "p", label: "power", unit: "W" },
] as const;

/** What a probe reads: a pin's voltage, else a part's current, else nothing. */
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
}

/** What frames carry about `part` and the parts inside it: an LED's current, a board pin's level,
 * a switch, an addressable LED's colour, a servo's angle, a screen's light and each live param.
 * A part with more than three addressable LEDs counts how many are lit. */
export function frameReadings(scene: SceneMessage, frame: FrameMessage | null, part: Ref): FrameReading[] {
  if (frame === null) return [];
  const within = (ref: string) => ref === part || ref.startsWith(`${part}.`);
  const name = (ref: string, whole: string) => (ref === part ? whole : ref.slice(part.length + 1));
  const out: FrameReading[] = [];
  scene.channels.leds.forEach((ref, k) => {
    if (within(ref)) out.push({ label: `${ref === part ? "" : `${name(ref, "")} `}LED current`, text: fmt(frame.led_a[k] ?? 0, "A") });
  });
  scene.channels.switches.forEach((ref, k) => {
    if (within(ref)) out.push({ label: name(ref, "contact"), text: frame.switches[k] === 1 ? "closed" : "open" });
  });
  scene.channels.horns.forEach((ref, k) => {
    if (within(ref)) out.push({ label: name(ref, "angle"), text: `${(frame.horn_deg?.[k] ?? 0).toFixed(1)}°` });
  });
  (scene.channels.screens ?? []).forEach((ref, k) => {
    if (within(ref)) out.push({ label: "screen light", text: `${Math.round((frame.screen_light?.[k] ?? 0) * 100)} %` });
  });
  const pixels = scene.channels.pixels.flatMap((ref, k) => (within(ref) ? [{ ref, rgb: frame.pixel_rgb[k] ?? [0, 0, 0] }] : []));
  if (pixels.length > 3) {
    const lit = pixels.filter(({ rgb }) => rgb.some((channel) => channel > 0)).length;
    out.push({ label: "pixels", text: `${lit} of ${pixels.length} lit` });
  } else {
    for (const { ref, rgb } of pixels) out.push({ label: name(ref, "colour"), text: `rgb(${rgb.join(", ")})` });
  }
  (scene.params ?? []).forEach((param, k) => {
    if (!within(param.ref)) return;
    const value = frame.params?.[k] ?? param.start;
    const unit = param.unit === "1" || param.bool === true ? "" : ` ${param.unit}`;
    out.push({ label: name(param.ref, param.ref), text: param.bool === true ? String(value !== 0) : `${formatValue(value)}${unit}` });
  });
  return out;
}

/** The most pins a Part card lists. A breadboard's hundreds of holes are no pin list. */
export const MOST_PINS = 40;

/** The pins of the part at `part`, by its labels when it has any, such as a board's `D2`, in
 * natural order. None for a part with more than {@link MOST_PINS}. */
export function pinsOf(scene: SceneMessage, part: Ref): string[] {
  const placed = instanceAt(scene, part.slice(1).split("."));
  if (placed === undefined) return [];
  const labels = Object.keys(placed.part.labels);
  const pins = (labels.length > 0 ? labels : Object.keys(placed.part.leads)).sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  return pins.length > MOST_PINS ? [] : pins;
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

/** `list` with `probe` pinned: in its place when it is pinned already, else last, keeping at most
 * one probe a colour by dropping the oldest. */
export function pinProbe(list: readonly Probe[], probe: Probe): Probe[] {
  if (list.some((each) => each.ref === probe.ref)) return list.map((each) => (each.ref === probe.ref ? probe : each));
  return [...list, probe].slice(-PROBE_COLOURS.length);
}
