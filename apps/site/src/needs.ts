// What a Block's page lists to buy. Each fact comes from the parts list of `orbe sheet`, which the build
// reads with orbe-wasm's `sheetParts`. This file only puts it in the page's words and order.
import { si } from "./format.ts";
import type { Sheet, SheetPart } from "./records.ts";

/** A shop's page for a thing. `note` is what the shop's entry adds, such as "holder only, no cells".
 * `opens` is the value its page opens at, when that is not the one the circuit takes. */
export interface Shop {
  readonly seller: string;
  readonly url: string;
  readonly note?: string;
  readonly opens?: string;
}

/** One thing to get for the circuit. */
export interface Need {
  /** The catalog id, or null for jumper wires. */
  readonly part: string | null;
  readonly count: number;
  readonly name: string;
  readonly detail: string;
  /** Its names in the scene. */
  readonly refs: readonly string[];
  /** The value the circuit takes, such as "10 k\u03a9". */
  readonly value?: string;
  /** A resistor's color bands, or none when no bands show its value. */
  readonly bands?: readonly string[];
  readonly shops: readonly Shop[];
  /** What to type in a shop's search, for a part with no link. */
  readonly search?: string;
}

const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

/** A title's thing and its detail: "Breadboard, 400 points" and "Nano (CH340 clone)" each have both. */
function nameAndDetail(title: string): readonly [string, string] {
  const comma = /^(.+?), (.+)$/.exec(title);
  const [, name, detail] = (comma?.[1]?.includes("(") ? null : comma) ?? /^(.+?) \((.+)\)$/.exec(title) ?? [];
  return name === undefined || detail === undefined ? [title, ""] : [name, capital(detail)];
}

const shop = ({ seller, url, shows }: SheetPart["buy"][number]): Shop => {
  const [, name, note] = /^(.+?) \((.+)\)$/.exec(seller) ?? [];
  return { seller: name ?? seller, url, ...(note === undefined ? {} : { note }), ...(shows === undefined ? {} : { opens: shows.replace(/ohm$/, "\u03a9") }) };
};

const listed = (texts: readonly (string | undefined)[]) => texts.filter(Boolean).join(", ");

export const bandsText = (bands: readonly string[] = []): string => (bands.length === 0 ? "" : `bands ${bands.join(", ")}`);

function partNeed({ part, title, refs, values = [], bands, buy, search }: SheetPart): Need {
  const [name, detail] = nameAndDetail(title ?? part);
  const value = listed(values.map((each) => (each.amount === undefined ? each.text : si(each.amount, each.unit))));
  const colors = bands && ((bands.four ?? bands.five)?.split(" ") ?? []);
  return {
    part,
    count: refs.length,
    name: value === "" ? name : `${value} ${name.charAt(0).toLowerCase()}${name.slice(1)}`,
    detail: capital(listed([detail, bandsText(colors)])),
    refs,
    ...(value === "" ? {} : { value }),
    ...(colors === undefined ? {} : { bands: colors }),
    shops: buy.map(shop),
    ...(search === undefined ? {} : { search }),
  };
}

const ENDS: Readonly<Record<string, string>> = {
  "pin pin": "Pin to pin (male to male), any color",
  "pin socket": "Pin to socket (male to female), any color",
  "socket socket": "Socket to socket (female to female), any color",
};

function jumperNeed({ qty, ends }: Sheet["jumpers"][number], alone: boolean): Need {
  const wires = qty === 1 ? "wire" : "wires";
  const [name, detail] =
    ends === undefined
      ? [`${alone ? "" : "more "}${wires}`, `From a part’s own lead or terminal, so ${qty === 1 ? "it" : "they"} may need no jumper`]
      : [`jumper ${wires}`, ENDS[ends.join(" ")] ?? `${capital(ends.join(" to "))}, any color`];
  return { part: null, count: qty, name, detail, refs: [], shops: [] };
}

/** The board first, then the parts in the scene's order, then what holds them, and the wires last. */
export function needs({ parts, jumpers }: Sheet, board: string): Need[] {
  const place = ({ part }: SheetPart) => (part === board ? 0 : /^(breadboard|usb-cable)/.test(part) ? 2 : 1);
  return [
    ...[...parts].sort((a, b) => place(a) - place(b)).map(partNeed),
    ...jumpers.map((each) => jumperNeed(each, jumpers.length === 1)),
  ];
}

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/** When someone last looked at the list's shop links, from their dates. */
export function checkedLine({ parts }: Sheet): string | null {
  const dates = parts.flatMap(({ buy }) => buy.map(({ checked }) => checked)).sort();
  const [first, last] = [dates[0], dates.at(-1)];
  if (first === undefined || last === undefined) return null;
  const say = (date: string, year: boolean) => {
    const [y, m, d] = date.split("-");
    return `${Number(d)} ${MONTHS[Number(m) - 1]}${year ? ` ${y}` : ""}`;
  };
  if (first === last) return `Shop links checked on ${say(last, true)}.`;
  return `Shop links checked between ${say(first, first.slice(0, 4) !== last.slice(0, 4))} and ${say(last, true)}.`;
}
