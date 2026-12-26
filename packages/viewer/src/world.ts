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

/** How a page renders one control: a slider over stops, a boolean toggle, or `-`/`+` stepper
 * buttons for cumulative integer detents (such as an encoder knob) or unbounded numeric inputs. */
export type ControlKind = "slider" | "toggle" | "stepper";

/** What one control sets, a world quantity or a part's live param, as the page shows it. */
export interface Control {
  /** The control's id and test id, such as `world-light` or `param-pot1-position`. */
  readonly id: string;
  /** The control widget the page renders for this param. */
  readonly kind: ControlKind;
  /** What the flat label says, such as `light` or `pot1.position`. */
  readonly label: string;
  /** The part path without `@`, such as `pot1` or `imu1`. Empty for a world quantity. */
  readonly part: string;
  /** The param's own name inside `part`, such as `position` or `accel_x`. Equals `label` for a
   * world quantity. */
  readonly name: string;
  /** The unit beside the number, empty for a fraction or bool. */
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
  /** The command that sends typed text verbatim for the session's `set` to parse. */
  readonly commandText: (text: string) => Command;
}

export function worldControl(quantity: WorldQuantity): Control {
  return {
    id: `world-${quantity.name}`,
    kind: "slider",
    label: quantity.name,
    part: "",
    name: quantity.name,
    unit: quantity.unit,
    start: quantity.start,
    stops: stops(quantity),
    min: quantity.min,
    max: quantity.max,
    command: (value) => ({ cmd: "set", quantity: quantity.name, value }),
    commandText: (text) => ({ cmd: "set", quantity: quantity.name, value: text }),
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

/** Maximum stops materialized for a slider before coarsening by an integer multiple of `step`. */
const MAX_STOPS = 10_000;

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
  const stride = rawCount > MAX_STOPS ? Math.ceil(rawCount / 1000) : 1;
  const step = clean(baseStep * stride);
  const count = Math.floor((hi - first) / step + 1e-9);
  for (let k = 0; k <= count; k += 1) values.push(clean(first + k * step));
  if (param.max !== undefined && (param.step === undefined || stride > 1)) {
    values.push(param.max);
  }
  return [...new Set(values.filter(inside))].sort((a, b) => a - b);
}

export function paramControl(param: LiveParam): Control {
  const label = param.ref.slice(1);
  const dot = label.lastIndexOf(".");
  const part = dot >= 0 ? label.slice(0, dot) : label;
  const name = dot >= 0 ? label.slice(dot + 1) : label;
  const kind = paramKind(param);
  return {
    id: `param-${label.replaceAll(".", "-")}`,
    kind,
    label,
    part,
    name,
    unit: param.bool || param.unit === "1" ? "" : param.unit,
    start: param.start,
    stops: kind === "slider" ? paramStops(param) : [],
    step: param.step ?? (kind === "stepper" ? 1 : undefined),
    min: param.min,
    max: param.max,
    above: param.above,
    below: param.below,
    command: (value) => ({ cmd: "set", ref: param.ref, value: param.bool ? value !== 0 : value }),
    commandText: (text) => ({ cmd: "set", ref: param.ref, value: text }),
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

/** One part's live param controls. Parts with more than 2 live inputs render in a collapsible
 * panel collapsed by default (such as a 6-axis IMU). */
export interface ParamGroup {
  readonly part: string;
  readonly collapsible: boolean;
  readonly items: readonly { readonly control: Control; readonly index: number }[];
}

export function groupParamControls(controls: readonly Control[]): ParamGroup[] {
  const byPart = new Map<string, { control: Control; index: number }[]>();
  controls.forEach((control, index) => {
    const list = byPart.get(control.part);
    if (list === undefined) byPart.set(control.part, [{ control, index }]);
    else list.push({ control, index });
  });
  return [...byPart.entries()].map(([part, items]) => ({
    part,
    collapsible: items.length > 2,
    items,
  }));
}

/** One slider's state. `idle` shows the frame's value. The others show `value`: `moving` while
 * the person moves the thumb and nothing is sent, `sending` while its `set` has no reply, and
 * `landing` once the session accepted it, until the next frame. */
export type Thumb =
  | { readonly kind: "idle" }
  | { readonly kind: "moving"; readonly value: number }
  | { readonly kind: "sending"; readonly value: number }
  | { readonly kind: "landing"; readonly value: number };

/** What happens to a slider. `frame` is the value the latest frame shows. `settle` is the
 * person letting go of the thumb, `back` a drag that is back at the `value` it began at, `send` a toggle or stepper click, and `land` an accepted typed
 * value returned by the session before the next frame arrives. */
export type ThumbEvent =
  | { readonly type: "move"; readonly value: number }
  | { readonly type: "settle"; readonly frame: number }
  | { readonly type: "back"; readonly value: number; readonly frame: number }
  | { readonly type: "send"; readonly value: number; readonly frame: number }
  | { readonly type: "replied"; readonly value: number; readonly ok: boolean; readonly frame: number }
  | { readonly type: "land"; readonly value: number; readonly frame: number }
  | { readonly type: "frame" };

export const IDLE: Thumb = { kind: "idle" };

/** The slider after `event`. A value the frame already shows sends nothing, since the session
 * refuses a `set` that changes nothing. */
export function nextThumb(thumb: Thumb, event: ThumbEvent): Thumb {
  switch (event.type) {
    case "move":
      return { kind: "moving", value: event.value };
    case "settle":
      if (thumb.kind !== "moving") return thumb;
      return thumb.value === event.frame ? IDLE : { kind: "sending", value: thumb.value };
    case "back":
      return event.value === event.frame ? IDLE : { kind: "landing", value: event.value };
    case "send":
      if (thumb.kind === "idle" && event.value === event.frame) return IDLE;
      if (thumb.kind === "sending" && thumb.value === event.value) return thumb;
      return { kind: "sending", value: event.value };
    case "replied":
      if (thumb.kind !== "sending" || thumb.value !== event.value) return thumb;
      return !event.ok || event.frame === event.value ? IDLE : { kind: "landing", value: event.value };
    case "land":
      if (thumb.kind === "moving" || thumb.kind === "sending") return thumb;
      return event.frame === event.value ? IDLE : { kind: "landing", value: event.value };
    case "frame":
      return thumb.kind === "landing" ? IDLE : thumb;
  }
}

/** The value a slider shows. */
export const shownValue = (thumb: Thumb, frame: number) => (thumb.kind === "idle" ? frame : thumb.value);
