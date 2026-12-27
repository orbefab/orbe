// The registry records docs/registry.md describes, as the pages read them. The build reads them
// from the registry `orbe-registry`'s tool wrote from this same commit.

export interface FileEntry {
  readonly path: string;
  readonly url: string;
  readonly sha256: string;
  readonly bytes: number;
  readonly license: string;
}

interface Common {
  readonly format: 1;
  readonly name: string;
  readonly version: string;
  readonly title: string;
  readonly description?: string;
  readonly categories?: readonly string[];
  readonly license: string;
  readonly registryDependencies: readonly string[];
  readonly files: readonly FileEntry[];
  readonly hash: string;
}

/** Where a value comes from: a datasheet's page, a closed form, an estimate where the sheet
 * gives no value, or the user's own scene. */
export type Source =
  | { readonly datasheet: { readonly doc: string; readonly at: string; readonly basis: string } }
  | { readonly closed_form: { readonly note: string } }
  | { readonly estimate: { readonly note: string } }
  | "user";

/** True when `source` is an estimate, a value the sheet does not give. */
export const isEstimate = (source: Source | undefined): boolean =>
  source !== undefined && source !== "user" && "estimate" in source;

/** One `{ value, unit }` in a part file's `model`, by its path there, such as
 * `rail.dropout_voltage` or `ratings.power.basis.sustained.tau`. */
export interface PartValue {
  readonly path: string;
  readonly value: number;
  readonly unit: string;
  readonly source?: Source;
  /** The value sits in `ratings` the record lists, so the Ratings table shows it. */
  readonly rated?: true;
}

/** A part inside another, with the title of each of its `not_simulated` notes. */
export interface InnerNotes {
  readonly id: string;
  readonly title: string;
  readonly notes: readonly string[];
}

/** What a part's page shows beyond its record, read from its part file and its children's
 * records: each model value with its source, and the notes of each part inside it. */
export interface PartCard {
  readonly values: readonly PartValue[];
  readonly inner: readonly InnerNotes[];
}

export interface Real {
  readonly maker?: string | null;
  readonly number?: string | null;
  readonly datasheet?: string | null;
  readonly generic?: boolean;
}

export interface Pin {
  readonly name: string;
  readonly leads?: readonly number[];
  readonly refs?: readonly string[];
}

export interface Choice {
  readonly name: string;
  readonly number?: string;
  readonly tint?: string;
}

export interface Param {
  readonly name: string;
  readonly unit?: string;
  readonly required?: boolean;
  readonly default?: number | string | null;
  readonly example?: number | string;
  readonly above?: number;
  readonly below?: number;
  readonly choices?: readonly Choice[];
  readonly file?: string;
}

export interface Rating {
  readonly name: string;
  readonly value: number | null;
  readonly unit?: string;
  readonly source?: Source;
  readonly characterized?: boolean;
}

export interface PartRecord extends Common {
  readonly type: "part";
  readonly real: Real;
  readonly pins: readonly Pin[];
  readonly params: readonly Param[];
  readonly ratings: readonly Rating[];
  readonly notSimulated: readonly { readonly what: string; readonly why: string }[];
  readonly docs?: readonly { readonly name: string; readonly url?: string }[];
  readonly buy?: readonly { readonly seller: string; readonly url: string; readonly checked: string }[];
  readonly lit?: { readonly of: string; readonly above: number; readonly unit: string };
  readonly dim?: { readonly of: string; readonly above: number; readonly unit: string };
  readonly pressable?: true;
  /** A board's holes, such as a breadboard's. Each hole is also one of `pins`. */
  readonly holes?: { readonly depth: number; readonly strips: readonly (readonly string[])[] };
}

export interface BlockRecord extends Common {
  readonly type: "block";
  readonly board: string;
}

export type ItemRecord = PartRecord | BlockRecord;

export interface IndexRow {
  readonly name: string;
  readonly type: "part" | "block";
  readonly version: string;
  readonly url: string;
  /** Absent or true when search and the parts list offer this part. */
  readonly listed?: boolean;
}

/** A dependency's id, from `<id>@<version>`. */
export const dependencyId = (dependency: string) => dependency.slice(0, dependency.lastIndexOf("@"));

/** One item as its pages show it: its newest record and whether search and the parts list offer it. */
export interface Item<R extends ItemRecord> {
  readonly record: R;
  /** False when search and the parts list leave this part out. Absent means they offer it. */
  readonly listed?: boolean;
}

/** What every page knows of the build. */
export interface Site {
  /** The registry's name, such as `@orbefab`. */
  readonly registry: string;
  /** orbe-wasm's version and the commit it was built from. */
  readonly engine: { readonly version: string; readonly commit: string | null };
}

/** One value a scene writes on a part, as the scene reader returns it. */
export interface SceneValue {
  readonly name: string;
  /** A number, in the param's SI unit. A duration is seconds. */
  readonly amount?: number;
  /** The param's unit, such as `ohm` or `1`. */
  readonly unit?: string;
  /** A choice, as written. */
  readonly text?: string;
  /** A file param's path, as written. */
  readonly file?: string;
}

/** One part a scene places, in the scene's order. */
export interface ScenePart {
  readonly ref: string;
  /** The catalog id. */
  readonly part: string;
  /** The part file has a press input. A child of this part does not count. */
  readonly press: boolean;
  readonly values: readonly SceneValue[];
}

/** One row of a Block's parts list, as `orbe sheet --json` gives it. */
export interface SheetPart {
  readonly part: string;
  /** Absent or null when the part file has none. */
  readonly title?: string | null;
  /** Its names in the scene, one for each to get. */
  readonly refs: readonly string[];
  readonly values?: readonly SceneValue[];
  /** A resistor's color bands, in words. Null where that many bands cannot show its value. */
  readonly bands?: { readonly four?: string | null; readonly five?: string | null };
  /** `shows` is the value the link opens at, when the row needs another. */
  readonly buy: readonly { readonly seller: string; readonly url: string; readonly checked: string; readonly shows?: string }[];
  /** What to search a shop for, on a part with no link. */
  readonly search?: string;
}

/** What a Block takes to build, from orbe-wasm's `sheetParts`: the parts, and the jumper wires by the
 * ends each needs, or with none for the wires on a part's own lead or terminal. */
export interface Sheet {
  readonly parts: readonly SheetPart[];
  readonly jumpers: readonly { readonly qty: number; readonly ends?: readonly string[] }[];
}

/** What `orbe part` prints for a part, from orbe-wasm's `partText`: each param's sentence, and
 * what follows each rating's value, such as ", peak", in the record's order. */
export interface PartText {
  readonly params: readonly string[];
  readonly ratings: readonly string[];
}

/** Everything the pages render from, as the build reads it from one registry build. `texts`
 * holds each Block text file a page can show, by its SHA-256. `scenes` is each Block's placed
 * parts, from the scene reader. */
export interface SiteData {
  readonly site: Site;
  readonly parts: readonly Item<PartRecord>[];
  readonly blocks: readonly Item<BlockRecord>[];
  readonly texts: Readonly<Record<string, string>>;
  readonly scenes: Readonly<Record<string, readonly ScenePart[]>>;
  /** What each Block takes to build, by Block id. */
  readonly sheets: Readonly<Record<string, Sheet>>;
  /** A sentence such as "Shown at 220 Ω." for a part page whose view draws a supplied value. */
  readonly shown: Readonly<Record<string, string>>;
  /** Each part's params and ratings in the words `orbe part` prints, by part id. */
  readonly described: Readonly<Record<string, PartText>>;
  /** Each part's model values and inner notes, by part id. */
  readonly cards: Readonly<Record<string, PartCard>>;
  /** Each listed part id that has a picture at /orbe/parts/<id>/picture.webp, and each Block id
   * that has one at /orbe/blocks/<id>/picture.webp. `rows` are the Blocks with a small one for the
   * list, at /orbe/blocks/<id>/small.webp, and `links` those with one for a link to their page, at
   * /orbe/blocks/<id>/link.jpg. */
  readonly pictures: Readonly<Record<"parts" | "blocks" | "rows" | "links", readonly string[]>>;
  /** How wide and how high the circuit is in a Block's pictures of the live view, as shares of the
   * picture's width, by the id of each Block that has them. They are at
   * /orbe/blocks/<id>/scene-dark.webp and scene-light.webp. */
  readonly scenePictures: Readonly<Record<string, readonly [wide: number, high: number]>>;
  /** Each Block that plays below real time on the slowest CI runner measured, with its card speed
   * from scripts/block-speed-floors, in simulated seconds per wall second. */
  readonly speeds: Readonly<Record<string, number>>;
  /** The address of the one file with everything the player reads to start it, by Block id. */
  readonly packs: Readonly<Record<string, string>>;
  /** How many wires each Block's scene draws, by Block id. */
  readonly wireCounts: Readonly<Record<string, number>>;
}
