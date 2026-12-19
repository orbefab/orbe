const PREFIXES: readonly (readonly [number, string])[] = [
  [1e6, "M"],
  [1e3, "k"],
  [1, ""],
  [1e-3, "m"],
  [1e-6, "µ"],
  [1e-9, "n"],
];

/** A value in its SI unit with a prefix, as `orbe part` prints it: `0.03` A is `30 mA`. A unit
 * of `1` is a bare number. */
export function si(value: number, unit = "1"): string {
  if (unit === "1") return String(value);
  // Zero is not above any prefix, and "0 pΩ" is not how a lower bound reads.
  if (value === 0) return `0 ${unit === "ohm" ? "Ω" : unit}`;
  const [scale, prefix] = PREFIXES.find(([scale]) => Math.abs(value) >= scale) ?? [1e-12, "p"];
  const scaled = (value / scale).toFixed(6).replace(/0+$/, "").replace(/\.$/, "");
  return `${scaled} ${prefix}${unit === "ohm" ? "Ω" : unit}`;
}

/** Units `si` sets a prefix on. Any other unit, such as `degC`, `ps` or `1/V`, prints its number
 * as written. */
const PREFIXED = new Set(["A", "V", "ohm", "s", "F", "W", "Hz", "H", "m"]);

/** A part file's value in its unit: with an SI prefix where the unit takes one, else as written
 * to six figures. A value below 1 p of its unit, such as a diode's saturation current, keeps its
 * exponent, since a prefix would round it to 0. */
export function quantity(value: number, unit: string): string {
  const small = value !== 0 && Math.abs(value) < 1e-12;
  if (!small && (unit === "1" || PREFIXED.has(unit))) return si(value, unit);
  const written = String(Number(value.toPrecision(6)));
  return unit === "1" ? written : `${written} ${unit === "ohm" ? "Ω" : unit}`;
}

/** A speed below this reads as under `1.00x`, so it is below real time. `orbe` prints the speed
 * of a run under the same cutoff. */
export const BELOW_REAL_TIME = 0.995;

/** A Block's speed below real time as its card says it, to two significant digits and as `orbe`
 * prints it: `0.0512` is "plays at 0.051x real time" and `0.4` is "plays at 0.40x real time". */
export function realTimeText(speed: number): string {
  let places = 2;
  let scale = 0.1;
  while (speed < scale && places < 6) {
    places += 1;
    scale /= 10;
  }
  return `plays at ${fixedEven(speed, places)}x real time`;
}

/** A positive number to `places` decimals, as Rust's `{:.N}` writes it. `toFixed` rounds an exact
 * tie up, and Rust rounds it to the even digit, so `0.125` is `0.12` here and in `orbe`. */
function fixedEven(value: number, places: number): string {
  // toFixed is exact to 100 places, and a tie ends one place past `places` with a 5.
  const exact = value.toFixed(100).replace(/0+$/, "");
  const fraction = exact.slice(exact.indexOf(".") + 1);
  if (fraction.length !== places + 1 || !fraction.endsWith("5")) return value.toFixed(places);
  const down = exact.slice(0, -1);
  return Number(down.at(-1)) % 2 === 0 ? down : value.toFixed(places);
}

/** A rating's name in words: `pin_current` is "Pin current". */
export function ratingName(name: string): string {
  const words = name.replaceAll("_", " ").toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** A byte count in B, kB or MB. */
export function size(bytes: number): string {
  if (bytes < 1000) return `${bytes} B`;
  if (bytes < 1_000_000) return `${(bytes / 1000).toFixed(1)} kB`;
  return `${(bytes / 1_000_000).toFixed(2)} MB`;
}

function unwrapParens(term: string): string {
  if (!term.startsWith("(") || !term.endsWith(")")) return term;
  let depth = 0;
  for (let i = 0; i < term.length; i += 1) {
    if (term[i] === "(") depth += 1;
    else if (term[i] === ")") {
      depth -= 1;
      if (depth === 0 && i < term.length - 1) return term;
    }
  }
  return depth === 0 ? term.slice(1, -1).trim() : term;
}

/** Splits an SPDX expression on top-level `AND` operators, keeping parenthesized groups intact. */
function spdxAndTerms(expression: string): string[] {
  const terms: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < expression.length; i += 1) {
    const ch = expression[i];
    if (ch === "(") depth += 1;
    else if (ch === ")") depth = Math.max(0, depth - 1);
    else if (depth === 0 && expression.startsWith(" AND ", i)) {
      terms.push(expression.slice(start, i).trim());
      i += 4;
      start = i + 1;
    }
  }
  terms.push(expression.slice(start).trim());
  return terms.filter((term) => term !== "");
}

/** Closed-box license line for a Block: the sketch's license, plus how many third-party licenses
 * the prebuilt program includes. */
export function blockLicenseSummary(expression: string): string {
  const terms = spdxAndTerms(expression);
  if (terms.length <= 1) return expression;
  const sketch = unwrapParens(terms[0] ?? expression);
  const extra = terms.length - 1;
  return `${sketch}, plus ${extra} third-party ${extra === 1 ? "license" : "licenses"}`;
}
