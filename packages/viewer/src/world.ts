import type { Command, LiveParam, WorldQuantity } from "./protocol";

/** Drops the binary noise of a sum such as `-40 + 3 * 0.5`. */
export const clean = (value: number) => Number(value.toPrecision(12));

/** The values a quantity's thumb steps through, ascending: its scale's values inside its range,
 * both ends of the range, and the value the scene starts it at. */
export function stops(quantity: WorldQuantity): number[] {
  const { min, max, scale, start } = quantity;
  const values = [min, max, start];
  if (scale.kind === "linear") {
    const count = Math.round((max - min) / scale.step);
    for (let k = 0; k <= count; k += 1) values.push(clean(min + k * scale.step));
  } else {
    values.push(0);
    for (let decade = 1; decade <= max; decade *= 10) {
      for (const digit of [1, 2, 3, 5]) values.push(digit * decade);
    }
  }
  return [...new Set(values.filter((value) => value >= min && value <= max))].sort((a, b) => a - b);
}

/** The index of the stop nearest `value`. */
export function nearest(stops: readonly number[], value: number): number {
  let best = 0;
  let gap = Number.POSITIVE_INFINITY;
  stops.forEach((stop, index) => {
    if (Math.abs(stop - value) < gap) {
      best = index;
      gap = Math.abs(stop - value);
    }
  });
  return best;
}

/** `value` as the page prints it, to six significant digits. */
export const formatValue = (value: number) => String(Number(value.toPrecision(6)));

/** An angle, such as a longitude, to the 0.0001 degrees it is set in. */
export const formatDegrees = (value: number) => `${Number(value.toFixed(4))}°`;

const SAID: Readonly<Record<string, string>> = { degC: "°C", "%RH": "%" };

/** The control's `value` as a person reads it, such as `40 %`, `7 cm` or `on`. */
export function sayValue({ kind, unit, min, above, max, below }: Control, value: number): string {
  if (kind === "toggle") return value === 0 ? "off" : "on";
  if (unit === "" && (min ?? above) === 0 && (max ?? below) === 1) return `${formatValue(value * 100)} %`;
  if (unit === "m" && Math.abs(value) < 1) return `${formatValue(value * 100)} cm`;
  if (unit === "deg") return formatDegrees(value);
  if (unit === "Pa") return `${Math.round(value / 100)} hPa`;
  return `${formatValue(value)} ${SAID[unit] ?? unit}`.trimEnd();
}

/** How a page renders one control: a slider over stops, a boolean toggle, or `-`/`+` stepper
 * buttons for cumulative integer detents (such as an encoder knob) or unbounded numeric inputs. */
export type ControlKind = "slider" | "toggle" | "stepper";

/** What one control sets, a world quantity or a part's live param, as the page shows it. */
export interface Control {
  /** The control's test id, such as `world-light` or `param-pot1-position`. */
  readonly id: string;
  /** The control widget the page renders for this param. */
  readonly kind: ControlKind;
  /** The param's own name inside its part, such as `position`, or the world quantity's. */
  readonly name: string;
  /** The unit as the part file writes it, empty for a fraction or bool. */
  readonly unit: string;
  /** The value the scene gives it at t = 0. */
  readonly start: number;
  /** The values a slider's thumb steps through, ascending. Empty for a stepper. */
  readonly stops: readonly number[];
  /** Increment per `-`/`+` click for a stepper, or declared `step` when present. */
  readonly step?: number;
  /** Inclusive lower bound, when declared. */
  readonly min?: number;
  /** Inclusive upper bound, when declared. */
  readonly max?: number;
  /** Exclusive lower bound, when declared. */
  readonly above?: number;
  /** Exclusive upper bound, when declared. */
  readonly below?: number;
  /** The command that sets `value` from a slider, stepper or toggle. */
  readonly command: (value: number) => Command;
}

export function worldControl(quantity: WorldQuantity): Control {
  return {
    id: `world-${quantity.name}`,
    kind: "slider",
    name: quantity.name,
    unit: quantity.unit,
    start: quantity.start,
    stops: stops(quantity),
    min: quantity.min,
    max: quantity.max,
    command: (value) => ({ cmd: "set", quantity: quantity.name, value }),
  };
}

/** Which widget a live param gets from its protocol fields:
 * - `bool: true` -> `"toggle"`
 * - missing either bound, or integer `step >= 1` on a dimensionless / detent count -> `"stepper"`
 * - bounded numeric param otherwise -> `"slider"` */
export function paramKind(param: LiveParam): ControlKind {
  if (param.bool) return "toggle";
  const bounded =
    (param.min !== undefined || param.above !== undefined) &&
    (param.max !== undefined || param.below !== undefined);
  if (!bounded) return "stepper";
  if (
    param.step !== undefined &&
    Number.isInteger(param.step) &&
    param.step >= 1 &&
    (param.unit === "1" || param.unit === "detent" || param.unit === "detents")
  ) {
    return "stepper";
  }
  return "slider";
}

/** How far one step of a param goes: its `step`, else a hundredth of its range rounded down to a
 * power of ten, else 1 for a param with no ends. */
export function stepOf(param: LiveParam): number {
  if (param.step !== undefined) return param.step;
  const lo = param.min ?? param.above;
  const hi = param.max ?? param.below;
  return lo === undefined || hi === undefined ? 1 : 10 ** Math.floor(Math.log10((hi - lo) / 100));
}

/** The most stops of a slider that all lie one `step` apart. */
const MAX_STOPS = 10_000;

/** How many steps of a distance one stop of its slider takes, `k` steps up. A hand moves things close
 * by, so the slider is fine there and gets coarser far away. */
const strideAt = (k: number) => [1, 2, 5, 10, 20].find((stride) => k < 20 * stride) ?? 50;

/** Counts of steps from 0 to `most` that lie ever farther apart, about twenty at each stride. A range
 * of very many steps, such as a longitude, is fine around its start this way and still reaches its ends. */
function widening(most: number): number[] {
  const counts: number[] = [];
  for (let k = 0, decade = 1; k <= most; ) {
    counts.push(k);
    if (k >= 200 * decade) decade *= 10;
    k += decade * ([1, 2, 5].find((stride) => k < 20 * stride * decade) ?? 10);
  }
  return counts;
}

/** The values a live param's thumb steps through: `0` and `1` for a bool param, its `step` when
 * declared, or a hundredth of its range rounded down to a power of ten, plus the value the scene
 * starts it at. */
export function paramStops(param: LiveParam): number[] {
  if (param.bool) return [0, 1];
  const lo = param.min ?? param.above;
  const hi = param.max ?? param.below;
  if (lo === undefined || hi === undefined) return [param.start];
  const baseStep = stepOf(param);
  const inside = (value: number) =>
    (param.min === undefined || value >= param.min) &&
    (param.above === undefined || value > param.above) &&
    (param.max === undefined || value <= param.max) &&
    (param.below === undefined || value < param.below);
  const values = [param.start];
  const first = param.min !== undefined ? lo : clean(lo + baseStep);
  const rawCount = Math.floor((hi - first) / baseStep + 1e-9);
  const many = rawCount > MAX_STOPS;
  if (many) {
    values.push(first);
    for (const k of widening(rawCount)) {
      values.push(clean(param.start - k * baseStep), clean(param.start + k * baseStep));
    }
  } else {
    for (let k = 0; k <= rawCount; k += param.unit === "m" ? strideAt(k) : 1) values.push(clean(first + k * baseStep));
  }
  if (param.max !== undefined && (param.step === undefined || many || param.unit === "m")) {
    values.push(param.max);
  }
  return [...new Set(values.filter(inside))].sort((a, b) => a - b);
}

export function paramControl(param: LiveParam): Control {
  const label = param.ref.slice(1);
  const kind = paramKind(param);
  return {
    id: `param-${label.replaceAll(".", "-")}`,
    kind,
    name: label.slice(label.lastIndexOf(".") + 1),
    unit: param.bool || param.unit === "1" ? "" : param.unit,
    start: param.start,
    stops: kind === "slider" ? paramStops(param) : [],
    step: param.step ?? (kind === "stepper" ? 1 : undefined),
    min: param.min,
    max: param.max,
    above: param.above,
    below: param.below,
    command: (value) => ({ cmd: "set", ref: param.ref, value: param.bool ? value !== 0 : value }),
  };
}

/** The next value when stepping a stepper control by one `direction` (`-1` or `+1`), or
 * `undefined` when that step would cross the control's bounds. */
export function stepValue(control: Control, current: number, direction: -1 | 1): number | undefined {
  const step = control.step ?? 1;
  const next = clean(current + direction * step);
  if (control.min !== undefined && next < control.min) return undefined;
  if (control.above !== undefined && next <= control.above) return undefined;
  if (control.max !== undefined && next > control.max) return undefined;
  if (control.below !== undefined && next >= control.below) return undefined;
  return next;
}
