// What lies under and around a build, and the light on it. Each background is a list of values, so
// one more needs no drawing code. The parts, their materials and the camera stay as they are.
import { useSyncExternalStore } from "react";
import type { Print } from "./mat-print";

/** One lamp of a room: where it stands, how wide and high it is, and how bright. */
export interface Lamp {
  readonly at: readonly [x: number, y: number, z: number];
  readonly size: readonly [wide: number, high: number];
  readonly light: number;
  readonly colour: string;
}

/** The room that every surface mirrors and is lit by. */
export interface Room {
  readonly up: string;
  readonly side: string;
  readonly down: string;
  /** Three lamps at most. */
  readonly lamps: readonly Lamp[];
}

/** Lines printed on the mat, or on the desk when there is no mat. Lengths are mm on the desk. */
export interface Lines {
  readonly colour: string;
  readonly cell: number;
  /** Every how many cells a line is bold. */
  readonly bold: number;
  /** The width and the strength of a thin line, and of a bold one. */
  readonly thin: readonly [mm: number, strength: number];
  readonly thick: readonly [mm: number, strength: number];
  /** Lines, dots where they would cross, dots with a cross at each bold one, or rings around
   * the zero of the mat. Lines when left out. */
  readonly as?: "lines" | "dots" | "crosses" | "rings";
}

export interface Background {
  readonly id: string;
  readonly name: string;
  /** Whether the page's cards are dark or light over it. */
  readonly theme: "dark" | "light";
  /** What the desk fades into, far away. */
  readonly back: string;
  readonly desk: string;
  /** How fast it fades: 0 not at all, 2 close around the build. */
  readonly fade: number;
  /** Streaks as in wood, clouds as in old paper, and fine speckle, each 0 to 1. */
  readonly grain?: { readonly wood?: number; readonly cloud?: number; readonly speck?: number };
  /** A mat or a sheet under the build. */
  readonly mat?: { readonly colour: string; readonly corner: number; readonly border?: readonly [mm: number, strength: number]; readonly print?: Print };
  readonly lines?: Lines;
  readonly key: { readonly colour: string; readonly strength: number; readonly from: readonly [number, number, number]; readonly soft: number };
  readonly room: Room;
  /** How strongly the room lights every surface. */
  readonly roomLight: number;
  /** How deep the lamp's shadow is on the desk, 0 to 1. */
  readonly shade: number;
  /** The same background for a light device. A background without one looks alike on every device. */
  readonly light?: Background;
}

/** A large soft box overhead and to the left, a strip behind, and a dim one opposite. */
const SOFT: Room = {
  up: "#a9aeb8",
  side: "#b4b8c0",
  down: "#6a6c72",
  lamps: [
    { at: [-5, 7, 1], size: [7, 6], light: 5, colour: "#ffffff" },
    { at: [2, 5, -8], size: [10, 1.6], light: 8, colour: "#ffffff" },
    { at: [9, 3, 2], size: [2.4, 5], light: 3, colour: "#dfe8ff" },
  ],
};
/** A tall window on the left, and a lamp across the room. */
const WINDOW: Room = {
  up: "#b4b2ae",
  side: "#b0aca6",
  down: "#6e6963",
  lamps: [
    { at: [-8, 4.7, -3.1], size: [5.6, 5.6], light: 11.5, colour: "#f3f7ff" },
    { at: [5, 7, 4], size: [2.5, 2.5], light: 5, colour: "#ffe9cf" },
  ],
};
const LAMP = { colour: "#fffaf3", from: [-0.62, 1, 0.12], soft: 5 } as const;
const SUN = { colour: "#fffaf4", from: [-0.95, 1, -0.35], soft: 6 } as const;
const MAT_LINES = { cell: 10, bold: 5, thin: [0.16, 0.3], thick: [0.3, 0.62] } as const;

const DARK_WOOD = { theme: "dark", back: "#1f1610", desk: "#543d2b", fade: 0.42, grain: { wood: 1 }, key: { ...SUN, strength: 2.1 }, room: WINDOW, roomLight: 0.58, shade: 0.75 } as const;
const PALE_WOOD = { theme: "light", back: "#c3ad8b", desk: "#d6c2a2", fade: 0.35, grain: { wood: 0.55 }, key: { ...SUN, strength: 1.8 }, room: WINDOW, roomLight: 0.7, shade: 0.6 } as const;

type Mat = NonNullable<Background["mat"]>;
/** A mat on the bench, with the colours of its sheet, its lines and its print on a dark device and on
 * a light one. */
function onBench(id: string, name: string, dark: readonly [sheet: string, line: string, ink: string], light: readonly [sheet: string, line: string, ink: string], mat: Omit<Mat, "colour" | "print"> & { readonly print: Omit<Print, "ink"> }, lines: Omit<Lines, "colour">): Background {
  const of = ([sheet, line, ink]: readonly [string, string, string]) => ({ mat: { ...mat, colour: sheet, print: { ...mat.print, ink } }, lines: { ...lines, colour: line } });
  return { id, name, ...DARK_WOOD, ...of(dark), light: { id, name, ...PALE_WOOD, ...of(light) } };
}

export const BACKGROUNDS: readonly Background[] = [
  onBench("orbe", "orbe mat", ["#33363c", "#9a9fa9", "#ccd0d6"], ["#bfbeb8", "#605f59", "#2d2d2b"],
    { corner: 6, print: { rim: [10, 10, 14], ticks: 0.8, numbers: { high: 2.4 }, mark: { as: "ring", high: 10, in: 8 } } }, { cell: 10, bold: 5, thin: [0.7, 0.5], thick: [0.25, 0.8], as: "crosses" }),
  onBench("quiet", "Quiet", ["#2b343d", "#71828f", "#a9b8c2"], ["#aeb9bd", "#5d6f7a", "#33424d"],
    { corner: 5, border: [0.3, 0.7], print: { rim: [5, 5, 12], mark: { as: "ring", high: 7, in: 6.4 } } }, MAT_LINES),
  onBench("cutting", "Cutting mat", ["#1f3f3d", "#7fa79c", "#c4dccf"], ["#a3b5ab", "#456a60", "#234a41"],
    { corner: 4, border: [0.3, 0.9], print: { rim: [10, 10, 17], ticks: 0.8, numbers: { high: 2.4, around: true }, angles: 50, mark: { as: "word", high: 5.4, in: 5.2 } } }, MAT_LINES),
  onBench("orbits", "Orbits", ["#292d38", "#8289a0", "#c3c8d8"], ["#c2bfb6", "#77746b", "#3c3b38"],
    { corner: 6, print: { rim: [9, 9, 5], numbers: { high: 2.2, every: 5 }, mark: { as: "ring", high: 10, in: "zero" } } }, { cell: 10, bold: 5, thin: [0.16, 0.28], thick: [0.3, 0.75], as: "rings" }),
  {
    id: "grid", name: "Grid", theme: "dark", back: "#0f1013", desk: "#25272e", fade: 1.5,
    lines: { colour: "#4a4e59", cell: 10, bold: 5, thin: [0.22, 0.5], thick: [0.34, 0.95] },
    key: { ...LAMP, strength: 1.8 }, room: SOFT, roomLight: 0.6, shade: 0.85,
  },
  {
    id: "bench", name: "Bench", theme: "dark", back: "#1f1610", desk: "#543d2b", fade: 0.42, grain: { wood: 1 },
    mat: { colour: "#2b343d", corner: 5, border: [0.3, 0.7] }, lines: { ...MAT_LINES, colour: "#71828f" },
    key: { ...SUN, strength: 2.1 }, room: WINDOW, roomLight: 0.58, shade: 0.75,
  },
  {
    id: "blueprint", name: "Blueprint", theme: "dark", back: "#0c1c30", desk: "#17375c", fade: 0.7, grain: { cloud: 0.16 },
    lines: { colour: "#8fb8dc", cell: 5, bold: 10, thin: [0.14, 0.24], thick: [0.26, 0.62] },
    key: { ...LAMP, strength: 1.8 }, room: SOFT, roomLight: 0.62, shade: 0.75,
  },
  {
    id: "plain", name: "Plain", theme: "light", back: "#dfdedb", desk: "#f3f2ef", fade: 1.6,
    key: { ...LAMP, strength: 1.55 }, room: SOFT, roomLight: 0.74, shade: 0.5,
  },
  {
    id: "oak", name: "Oak bench", theme: "light", back: "#c3ad8b", desk: "#d6c2a2", fade: 0.35, grain: { wood: 0.55 },
    mat: { colour: "#5b6b78", corner: 5, border: [0.3, 0.7] }, lines: { ...MAT_LINES, colour: "#b4c2cc" },
    key: { ...SUN, strength: 1.8 }, room: WINDOW, roomLight: 0.7, shade: 0.6,
  },
  {
    id: "paper", name: "Graph paper", theme: "light", back: "#b08c62", desk: "#c8a67b", fade: 0.4, grain: { wood: 0.7 },
    mat: { colour: "#f1efe4", corner: 1, border: [0.2, 0.55] }, lines: { colour: "#6fa3b8", cell: 5, bold: 10, thin: [0.14, 0.34], thick: [0.22, 0.75] },
    key: { ...SUN, strength: 1.7 }, room: WINDOW, roomLight: 0.7, shade: 0.55,
  },
];

const KEY = "orbe-viewer-background";
const listeners = new Set<() => void>();
let current: Background | undefined;
let device: "dark" | "light" | undefined;

const named = (id: string | null): Background | undefined => BACKGROUNDS.find((each) => each.id === id);
const tell = () => {
  for (const listener of listeners) listener();
};

/** Whether the device is light or dark. A page that has a choice of its own hands it to setDevice. */
function deviceTheme(): "dark" | "light" {
  if (device !== undefined) return device;
  const asked = new URLSearchParams(window.location.search).get("theme");
  if (asked === "light" || asked === "dark") return (device = asked);
  const query = typeof window.matchMedia === "function" ? window.matchMedia("(prefers-color-scheme: light)") : undefined;
  query?.addEventListener?.("change", (event) => setDevice(event.matches ? "light" : "dark"));
  device = query?.matches === true ? "light" : "dark";
  return device;
}

export function setDevice(next: "dark" | "light"): void {
  device = next;
  tell();
}

/** The one in the address, else the one this browser kept, else orbe's own. */
function first(): Background {
  let kept: string | null = null;
  try {
    kept = window.localStorage.getItem(KEY);
  } catch {
    // A private window keeps nothing.
  }
  return named(new URLSearchParams(window.location.search).get("background")) ?? named(kept) ?? (BACKGROUNDS[0] as Background);
}

/** `of` as this device shows it. */
export function shown(of: Background): Background {
  return deviceTheme() === "light" ? (of.light ?? of) : of;
}

export function background(): Background {
  current ??= first();
  return shown(current);
}

export function setBackground(id: string): void {
  const next = named(id);
  if (next === undefined || next === current) return;
  current = next;
  try {
    window.localStorage.setItem(KEY, id);
  } catch {
    // A private window or a sandboxed frame keeps nothing, and the view works the same.
  }
  tell();
}

export function useBackground(): Background {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, background);
}
