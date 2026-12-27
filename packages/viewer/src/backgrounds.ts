// What lies under and around a build, and the light on it. Each background is a list of values, so
// one more needs no drawing code. The parts and the camera stay as they are on each.
import { useSyncExternalStore } from "react";
import { storedWord } from "./stored";

/** What is printed around the lines, in mm. The lines cover a whole number of cm each way, and the
 * print is on the rim around them, where no part of the build stands. */
export interface Print {
  readonly ink: string;
  /** A line for each mm along the front and the left, and how strong it is, 0 to 1. */
  readonly ticks?: number;
  /** The cm along the front and the left, or along all four sides, how high a number is, and every
   * how many cm there is one. */
  readonly numbers?: { readonly high: number; readonly around?: boolean; readonly every?: number };
  /** The radius of a fan of angles, 15 degrees apart, from the back left corner of the lines. */
  readonly angles?: number;
  /** orbe's ring, by its outer size. Its middle is on the zero that the lines and the numbers count
   * from, at the front left, or at the back right, `in` mm from the edge. */
  readonly mark?: { readonly high: number; readonly in: number | "zero" };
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
   * them. As rings, they go around the zero. */
  readonly lines?: { readonly colour: string; readonly as?: "lines" | "crosses" | "rings"; readonly cell: number; readonly bold: number; readonly thin: Line; readonly thick: Line };
  /** How far the mat goes past its lines at the sides, at the front and at the back. */
  readonly rim?: readonly [sides: number, front: number, back: number];
  readonly print?: Print;
  /** The lamp that casts the shadow. */
  readonly lamp: number;
  /** The light from all around: its colour from above and from below, and how strong it is. */
  readonly room: readonly [above: string, below: string, strength: number];
  /** The same background on a light page. One without it looks alike on both. */
  readonly light?: Background;
}

type Line = readonly [mm: number, strength: number];

const DARK_WOOD = { theme: "dark", desk: "#6b4d36", back: "#1f1610", fade: 0.42, wood: 1, lamp: 2.1, room: ["#eef2ff", "#4a4038", 1.25] } as const;
const PALE_WOOD = { theme: "light", desk: "#dcc7a5", back: "#c3ad8b", fade: 0.35, wood: 0.55, lamp: 2, room: ["#f6f7ff", "#a39a8e", 1.5] } as const;

type Inks = readonly [mat: string, line: string, ink: string];
type Sheet = Pick<Background, "id" | "name" | "rim"> & { mat: Omit<NonNullable<Background["mat"]>, "colour">; lines: Omit<NonNullable<Background["lines"]>, "colour">; print: Omit<Print, "ink"> };

/** A mat on a wooden bench, with its colours on a dark page and on a light one. */
function onBench({ mat, lines, print, ...of }: Sheet, dark: Inks, light: Inks): Background {
  const inked = ([sheet, line, ink]: Inks) => ({ ...of, mat: { ...mat, colour: sheet }, lines: { ...lines, colour: line }, print: { ...print, ink } });
  return { ...DARK_WOOD, ...inked(dark), light: { ...PALE_WOOD, ...inked(light) } };
}

/** The first is the one a page starts with. */
export const BACKGROUNDS: readonly [Background, ...Background[]] = [
  onBench(
    {
      id: "orbe", name: "orbe mat", rim: [10, 10, 14], mat: { corner: 6 }, lines: { as: "crosses", cell: 10, bold: 5, thin: [0.7, 0.5], thick: [0.25, 0.8] },
      print: { ticks: 0.8, numbers: { high: 2.4 }, mark: { high: 10, in: 8 } },
    },
    ["#3f434a", "#aeb3be", "#dfe3ea"],
    ["#c8c7c1", "#605f59", "#2d2d2b"],
  ),
  onBench(
    {
      id: "orbits", name: "Orbits", rim: [9, 9, 5], mat: { corner: 6 }, lines: { as: "rings", cell: 10, bold: 5, thin: [0.16, 0.28], thick: [0.3, 0.75] },
      print: { numbers: { high: 2.2, every: 5 }, mark: { high: 10, in: "zero" } },
    },
    ["#333845", "#979fb9", "#d6dcee"],
    ["#cbc8bf", "#77746b", "#3c3b38"],
  ),
  {
    id: "grid", name: "Grid", theme: "dark", desk: "#2a2d35", back: "#0f1013", fade: 1.5,
    lines: { colour: "#555a67", cell: 10, bold: 5, thin: [0.22, 0.5], thick: [0.34, 0.95] },
    lamp: 2, room: ["#f2f5fa", "#3a3c42", 1.25],
  },
  {
    id: "blueprint", name: "Blueprint", theme: "dark", desk: "#1b4170", back: "#0c1c30", fade: 0.7,
    lines: { colour: "#9cc4e8", cell: 5, bold: 10, thin: [0.14, 0.24], thick: [0.26, 0.62] },
    lamp: 2, room: ["#f2f5fa", "#3a4656", 1.25],
  },
  {
    id: "plain", name: "Plain", theme: "light", desk: "#f3f2ef", back: "#dfdedb", fade: 1.6,
    lamp: 1.7, room: ["#ffffff", "#b4b4b4", 1.7],
  },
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
  return light ? (of.light ?? of) : of;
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
