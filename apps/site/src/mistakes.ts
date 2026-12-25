import type { BlockFiles } from "@orbe/viewer";

/** One way the circuit can be wired: what its switch says, and the words before and after the person tries it. */
export interface Way {
  readonly choice: string;
  readonly before: string;
  readonly after: string;
}

/** A mistake a person can make on a Block and take back. `{value}` in `after` is what orbe read,
 * and the page shows `wrong.after` only once orbe has raised every warning in `warns`. */
export interface Mistake {
  readonly id: string;
  readonly block: string;
  readonly name: string;
  /** The parts the camera frames, or none for the whole build. */
  readonly focus?: readonly string[];
  /** The part to take out, the wire to pull by its two ends, and the wire to put in. */
  readonly edit: { readonly out?: string; readonly pull?: readonly [string, string]; readonly wire?: readonly [string, string, string] };
  readonly button: string;
  /** What the person does with the button before there is something to say. */
  readonly after: "press" | "release";
  readonly right: Way;
  readonly wrong: Way;
  /** What to do once the right way was tried, said until the mistake was. */
  readonly next: string;
  readonly why: string;
  /** What the number leaves out. */
  readonly note?: string;
  /** The reading to hold against its limit, in the unit's base, such as amps. */
  readonly meter?: { readonly ref: string; readonly label: string; readonly unit: "mA" | "V"; readonly limit: number };
  /** Each warning orbe must raise, as `code ref`. */
  readonly warns: readonly string[];
}

export const MISTAKES: readonly Mistake[] = [
  {
    id: "led-resistor",
    block: "nano-button-led",
    name: "The LED's resistor",
    focus: ["btn1", "led1"],
    edit: { out: "r1", wire: ["bb.d25", "bb.d29", "#d12b2b"] },
    button: "btn1",
    after: "press",
    right: {
      choice: "With the resistor",
      before: "Hold the button to light the LED. The bar shows its current, which is how much electricity flows through it.",
      after: "The LED gets {value}. It is made for {limit} at most, so all is well.",
    },
    wrong: {
      choice: "Plain wire instead",
      before: "A plain wire sits where the resistor was. Hold the button again.",
      after:
        "Too much. The LED gets about three times what it is made for, and the pin that feeds it is past its limit too. Past its limit, a part can be damaged for good. orbe can't say when.",
    },
    next: "Now put a plain wire in the resistor's place.",
    why: "An LED hardly holds current back by itself. The resistor does that job.",
    note: "A real Nano's pin may give only half as much. Half is still too much for both.",
    meter: { ref: "led1.i", label: "Current through the LED", unit: "mA", limit: 0.03 },
    warns: ["rating.current led1.i", "rating.current nano.D13"],
  },
  {
    id: "button-resistor",
    block: "nano-button-led",
    name: "The button's resistor",
    focus: ["btn1", "led1"],
    edit: { out: "r2" },
    button: "btn1",
    after: "release",
    right: {
      choice: "With the resistor",
      before: "Press the button, then let go.",
      after: "The light goes on, and off again when you let go.",
    },
    wrong: {
      choice: "Without it",
      before: "The resistor is out. Press the button, then let go.",
      after:
        "You let go, and the light stays on. With the button up, nothing is joined to the pin, so it has no clear on or off. On your table it may stay on, go dark or flicker.",
    },
    next: "Now take the resistor out.",
    why: "While the button is up, the resistor joins the pin to 0 V. That is a clear off.",
    warns: ["chip.floating_input nano.D2"],
  },
  {
    id: "five-volts",
    block: "devkitc-button-led",
    name: "5 V on a 3.3 V board",
    edit: { pull: ["bb.j28", "bb.Z28"], wire: ["bb.j28", "bb.j2", "#d12b2b"] },
    button: "btn1",
    after: "press",
    right: {
      choice: "Button to GND",
      before: "Press the button. The light on the board changes colour.",
      after: "The pin sees {value} at most, and it is made for up to {limit}.",
    },
    wrong: {
      choice: "Button to 5 V",
      before: "The button now joins the pin to 5 V. Press it.",
      after: "The pin gets {value}, and it is made for {limit} at most. That can damage the board for good. And nothing looks wrong: the light just doesn't change.",
    },
    next: "Now move the button's wire to 5 V, as on many Arduino drawings.",
    why: "An ESP32 works at 3.3 V and an Arduino Nano at 5 V. What is fine on one can harm the other.",
    meter: { ref: "board.GPIO4", label: "Volts on the pin", unit: "V", limit: 3.6 },
    warns: ["rating.voltage board.GPIO4"],
  },
];

export const mistakesOf = (block: string) => MISTAKES.filter((mistake) => mistake.block === block);

export const amount = (value: number, unit: "mA" | "V") => (unit === "mA" ? `${Math.round(value * 1000)} mA` : `${value.toFixed(1)} V`);

/** `text` with orbe's reading and the part's limit in it. */
export function told(text: string, { meter }: Mistake, value: number): string {
  if (meter === undefined) return text;
  return text.replace("{value}", amount(value, meter.unit)).replace("{limit}", amount(meter.limit, meter.unit));
}

interface Scene {
  parts: Record<string, unknown>;
  layout: Record<string, unknown>;
  wires: [string, string, unknown?][];
}

/** The Block's files with the mistake in its scene. It throws when the scene no longer holds what the mistake changes. */
export function withMistake(files: BlockFiles, { id, edit }: Mistake): BlockFiles {
  const text = new TextDecoder().decode(files.files.get("scene.jsonc"));
  const plain = text.replace(/("(?:\\.|[^"\\])*")|\/\/[^\n]*/g, "$1").replace(/,(\s*[}\]])/g, "$1");
  const scene = JSON.parse(plain) as Scene;
  const { out, pull, wire } = edit;
  if (out !== undefined) {
    if (scene.parts[out] === undefined) throw new Error(`${id}: ${files.name} has no ${out}`);
    delete scene.parts[out];
    delete scene.layout[out];
  }
  if (pull !== undefined) {
    const kept = scene.wires.filter(([a, b]) => a !== pull[0] || b !== pull[1]);
    if (kept.length !== scene.wires.length - 1) throw new Error(`${id}: ${files.name} has no wire ${pull.join(" to ")}`);
    scene.wires = kept;
  }
  if (wire !== undefined) scene.wires.push([wire[0], wire[1], { color: wire[2] }]);
  return { ...files, files: new Map([...files.files, ["scene.jsonc", new TextEncoder().encode(JSON.stringify(scene))]]) };
}

/** What a session's `snapshot` holds that a mistake needs. */
interface Snapshot {
  readonly diagnostics: readonly { readonly code: string; readonly refs: readonly string[]; readonly accepted?: unknown }[];
  readonly parts: readonly { readonly refs: readonly string[]; readonly value: Record<string, number> | null; readonly pins: Record<string, { readonly v: number }> }[];
}

/** orbe's warnings now, as `code ref`, and the mistake's reading, from a `snapshot` reply's data. */
export function readSnapshot(data: unknown, { meter }: Mistake): { warned: readonly string[]; value: number } {
  const { diagnostics, parts } = data as Snapshot;
  const [ref = "", field = ""] = meter?.ref.split(".") ?? [];
  const part = parts.find(({ refs }) => refs.includes(ref));
  return {
    warned: diagnostics.filter(({ accepted }) => accepted === undefined).flatMap(({ code, refs }) => refs.map((at) => `${code} ${at}`)),
    value: part?.value?.[field] ?? part?.pins[field]?.v ?? 0,
  };
}
