// What lies under and around a build, and the light on it. Each background is a list of values, so
// one more needs no drawing code. The parts and the camera stay as they are on each.
import { useSyncExternalStore } from "react";
import { storedWord } from "./stored";

/** What is printed on the mat, or on the desk when there is no mat, in mm. The lines cover a field of
 * whole cm, and the print is on the rim around it, where no part of the build stands. */
export interface Print {
  readonly ink: string;
  /** How far the rim goes past the field. */
  readonly rim: readonly [sides: number, front: number, back: number];
  /** Where the middle of orbe's ring is, from the field's back right corner. */
  readonly ring: readonly [left: number, back: number];
  /** A line for each mm along the front and the left, and how strong it is, 0 to 1. */
  readonly ticks?: number;
  /** The cm, how high a number is, and every how many cm there is one. They count along the front and
   * the left from the corner between them, or along the back and the right from the ring. */
  readonly numbers?: { readonly high: number; readonly every?: number; readonly from?: "ring" };
  /** A fan of angles, 15 degrees apart, from the back left corner of the field: its radius, and how
   * strong it is. */
  readonly angles?: Line;
}

export interface Background {
  readonly id: string;
  readonly name: string;
  /** Whether the bar and the cards over it are dark or light. */
  readonly theme: "dark" | "light";
  readonly desk: string;
  /** What the desk fades into far away, and how soon: 0 never, 2 close around the build. */
  readonly back: string;
  readonly fade: number;
  /** How strong the desk's wood grain is, 0 to 1. */
  readonly wood?: number;
  /** A mat under the build, how round its corners are, and the line around its field. */
  readonly mat?: { readonly colour: string; readonly corner: number; readonly border?: Line };
  /** Lines each `cell` mm, and a bold one each `bold` cells. As crosses, `thin` is the dots between
   * them. As rings, they go around orbe's ring. */
  readonly lines?: { readonly colour: string; readonly as?: "lines" | "crosses" | "rings"; readonly cell: number; readonly bold: number; readonly thin: Line; readonly thick: Line };
  readonly print: Print;
  /** The lamp that casts the shadow. */
  readonly lamp: number;
  /** The light from all around: its colour from above and from below, and how strong it is. */
  readonly room: readonly [above: string, below: string, strength: number];
  /** The same background on a light page. */
  readonly light?: Background;
}

type Line = readonly [mm: number, strength: number];

/** The bench a mat lies on, and the light on a desk with no mat. */
const WOOD = {
  dark: { desk: "#6b4d36", back: "#1f1610", fade: 0.42, wood: 1, lamp: 2.1, room: ["#eef2ff", "#4a4038", 1.25] },
  light: { desk: "#dcc7a5", back: "#c3ad8b", fade: 0.35, wood: 0.55, lamp: 2, room: ["#f6f7ff", "#a39a8e", 1.5] },
} as const;
const DESK = {
  dark: { lamp: 2, room: ["#f2f5fa", "#3a3c42", 1.25] },
  light: { lamp: 1.7, room: ["#ffffff", "#b4b4b4", 1.7] },
} as const;

type Inks = readonly [mat: string, line: string, ink: string, back?: string];
type Drawn = Pick<Background, "id" | "name"> & {
  readonly fade?: number;
  readonly mat?: Omit<NonNullable<Background["mat"]>, "colour">;
  readonly lines?: Omit<NonNullable<Background["lines"]>, "colour">;
  readonly print: Omit<Print, "ink">;
};

/** A background with its colours on a dark page and on a light one: the mat's or else the desk's, the
 * lines', the print's, and what a desk with no mat fades into. */
function both({ mat, lines, print, fade = 0, ...of }: Drawn, dark: Inks, light: Inks): Background {
  const inked = (theme: "dark" | "light", [sheet, line, ink, back = sheet]: Inks): Background => ({
    ...of,
    theme,
    ...(mat === undefined ? { ...DESK[theme], desk: sheet, back, fade } : { ...WOOD[theme], mat: { ...mat, colour: sheet } }),
    ...(lines === undefined ? {} : { lines: { ...lines, colour: line } }),
    print: { ...print, ink },
  });
  return { ...inked("dark", dark), light: inked("light", light) };
}

/** On a desk with no mat, the ring fills one cm of the grid. */
const ON_DESK = { rim: [0, 0, 10], ring: [5, 5] } as const;

/** The first is the one a page starts with. */
export const BACKGROUNDS: readonly [Background, ...Background[]] = [
  both(
    {
      id: "orbe", name: "orbe mat", mat: { corner: 6 }, lines: { as: "crosses", cell: 10, bold: 5, thin: [0.85, 0.62], thick: [0.3, 0.85] },
      print: { rim: [10, 10, 14], ring: [5, 6], ticks: 0.95, numbers: { high: 2.4 } },
    },
    ["#3f434a", "#aeb3be", "#dfe3ea"],
    ["#c8c7c1", "#54534e", "#2d2d2b"],
  ),
  both(
    {
      id: "orbits", name: "Orbits", mat: { corner: 6 }, lines: { as: "rings", cell: 10, bold: 5, thin: [0.16, 0.3], thick: [0.3, 0.75] },
      print: { rim: [10, 6, 10], ring: [0, 0], numbers: { high: 2.4, every: 5, from: "ring" } },
    },
    ["#333845", "#979fb9", "#d6dcee"],
    ["#cbc8bf", "#77746b", "#3c3b38"],
  ),
  both(
    {
      id: "cutting", name: "Cutting mat", mat: { corner: 4, border: [0.26, 0.6] }, lines: { cell: 10, bold: 5, thin: [0.16, 0.24], thick: [0.26, 0.5] },
      print: { rim: [10, 10, 14], ring: [5, 6], ticks: 0.7, numbers: { high: 2.4 }, angles: [50, 0.5] },
    },
    ["#373b45", "#90959f", "#b9bcc5"],
    ["#e6e5df", "#8b8d92", "#5d6068"],
  ),
  both(
    { id: "grid", name: "Grid", fade: 1.5, lines: { cell: 10, bold: 5, thin: [0.22, 0.5], thick: [0.34, 0.95] }, print: ON_DESK },
    ["#2a2d35", "#555a67", "#7a8092", "#0f1013"],
    ["#dcdcd8", "#a3a5a8", "#85878c", "#c3c3bf"],
  ),
  both(
    { id: "blueprint", name: "Blueprint", fade: 0.7, lines: { cell: 5, bold: 10, thin: [0.14, 0.24], thick: [0.26, 0.62] }, print: ON_DESK },
    ["#1b4170", "#9cc4e8", "#6a9ac6", "#0c1c30"],
    ["#dbe5ec", "#4f86b5", "#6d9cc4", "#bccddb"],
  ),
  both({ id: "plain", name: "Plain", fade: 1.6, print: ON_DESK }, ["#31343c", "#31343c", "#575c69", "#141519"], ["#f3f2ef", "#f3f2ef", "#b9b8b3", "#dfdedb"]),
];

const KEY = "orbe-viewer-background";
const named = (id: string | null): Background | undefined => BACKGROUNDS.find((each) => each.id === id);
let picked = named(storedWord.get(KEY));
const listeners = new Set<() => void>();
const lightDevice = () => window.matchMedia("(prefers-color-scheme: light)");

export function pickBackground(id: string): void {
  picked = named(id);
  storedWord.set(KEY, id);
  for (const listener of listeners) listener();
}

/** `of` as this page shows it: light or dark as the class on `<html>` says, and with neither class as
 * the device is. */
export function shown(of: Background): Background {
  const { classList } = document.documentElement;
  const light = classList.contains("light") || (!classList.contains("dark") && lightDevice().matches);
  return (light ? of.light : undefined) ?? of;
}

export const background = (): Background => shown(picked ?? BACKGROUNDS[0]);

function subscribe(listener: () => void): () => void {
  const observer = new MutationObserver(listener);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
  const device = lightDevice();
  device.addEventListener("change", listener);
  listeners.add(listener);
  return () => {
    observer.disconnect();
    device.removeEventListener("change", listener);
    listeners.delete(listener);
  };
}

export const useBackground = (): Background => useSyncExternalStore(subscribe, background);
