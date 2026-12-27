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
  /** Lines, dots where they would cross, dots with a cross at each bold one, or circles around
   * orbe's ring. Lines when left out. */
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
  readonly mat?: { readonly colour: string; readonly corner: number; readonly border?: readonly [mm: number, strength: number] };
  /** Rulers, numbers and orbe's ring, on the mat, or on the desk when there is no mat. */
  readonly print?: Print;
  readonly lines?: Lines;
  readonly key: { readonly colour: string; readonly strength: number; readonly from: readonly [number, number, number]; readonly soft: number };
  readonly room: Room;
  /** How strongly the room lights every surface. */
  readonly roomLight: number;
  /** How deep the lamp's shadow is on the desk, 0 to 1. */
  readonly shade: number;
  /** The same background for a light device. */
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
const MAT_LINES = { cell: 10, bold: 5, thin: [0.16, 0.24], thick: [0.26, 0.5] } as const;

/** The bench a mat lies on: dark wood, or oak on a light device. */
const WOOD = {
  dark: { theme: "dark", back: "#1f1610", desk: "#543d2b", fade: 0.42, grain: { wood: 1 }, key: { ...SUN, strength: 2.1 }, room: WINDOW, roomLight: 0.58, shade: 0.75 },
  light: { theme: "light", back: "#c3ad8b", desk: "#d6c2a2", fade: 0.35, grain: { wood: 0.55 }, key: { ...SUN, strength: 1.8 }, room: WINDOW, roomLight: 0.7, shade: 0.6 },
} as const;
/** A desk with no mat, in the light of a room with soft lamps. */
const DESK = {
  dark: { theme: "dark", key: { ...LAMP, strength: 1.8 }, room: SOFT, roomLight: 0.6, shade: 0.8 },
  light: { theme: "light", key: { ...LAMP, strength: 1.55 }, room: SOFT, roomLight: 0.74, shade: 0.5 },
} as const;

/** What a background has in each theme: the sheet or the desk and what it fades into, its lines, and
 * the ink of its print. The ring has the ink's tone, and its dot is orange everywhere. */
interface Tones {
  readonly sheet: string;
  readonly back?: string;
  readonly line: string;
  readonly ink: string;
}
interface Drawn {
  readonly mat?: Omit<NonNullable<Background["mat"]>, "colour">;
  readonly print: Omit<Print, "ink">;
  readonly lines?: Omit<Lines, "colour">;
  readonly fade?: number;
  readonly grain?: Background["grain"];
}

/** One background for a dark device, and the same for a light one. */
function both(id: string, name: string, { mat, print, lines, fade = 0, grain }: Drawn, dark: Tones, light: Tones): Background {
  const of = (theme: "dark" | "light", { sheet, back = sheet, line, ink }: Tones): Background => ({
    id,
    name,
    ...(mat === undefined ? { ...DESK[theme], desk: sheet, back, fade, ...(grain === undefined ? {} : { grain }) } : { ...WOOD[theme], mat: { ...mat, colour: sheet } }),
    ...(lines === undefined ? {} : { lines: { ...lines, colour: line } }),
    print: { ...print, ink },
  });
  return { ...of("dark", dark), light: of("light", light) };
}

/** On a desk with no mat the ring fills one cm of the grid, past the build's back right corner. */
const ON_DESK = { rim: [0, 0, 10], ring: [5, 5] } as const;

export const BACKGROUNDS: readonly Background[] = [
  both("orbe", "orbe mat",
    { mat: { corner: 6 }, print: { rim: [10, 10, 14], ring: [5, 6], ticks: 0.95, numbers: { high: 2.4 } }, lines: { cell: 10, bold: 5, thin: [0.85, 0.62], thick: [0.3, 0.85], as: "crosses" } },
    { sheet: "#33363c", line: "#9a9fa9", ink: "#ccd0d6" },
    { sheet: "#bfbeb8", line: "#54534e", ink: "#2d2d2b" }),
  both("orbits", "Orbits",
    { mat: { corner: 6 }, print: { rim: [10, 6, 10], ring: [0, 0], numbers: { high: 2.4, every: 5, from: "ring" } }, lines: { cell: 10, bold: 5, thin: [0.16, 0.3], thick: [0.3, 0.75], as: "rings" } },
    { sheet: "#292d38", line: "#8289a0", ink: "#c3c8d8" },
    { sheet: "#c2bfb6", line: "#77746b", ink: "#3c3b38" }),
  both("cutting", "Cutting mat",
    { mat: { corner: 4, border: [0.26, 0.6] }, print: { rim: [10, 10, 14], ring: [5, 6], ticks: 0.7, numbers: { high: 2.4 }, angles: [50, 0.5] }, lines: MAT_LINES },
    { sheet: "#2c2f38", line: "#7c818d", ink: "#a4a7b0" },
    { sheet: "#dddcd6", line: "#8b8d92", ink: "#5d6068" }),
  both("grid", "Grid",
    { print: ON_DESK, fade: 1.5, lines: { cell: 10, bold: 5, thin: [0.22, 0.5], thick: [0.34, 0.95] } },
    { sheet: "#25272e", back: "#0f1013", line: "#4a4e59", ink: "#6b7080" },
    { sheet: "#dcdcd8", back: "#c3c3bf", line: "#a3a5a8", ink: "#85878c" }),
  both("blueprint", "Blueprint",
    { print: ON_DESK, fade: 0.7, grain: { cloud: 0.16 }, lines: { cell: 5, bold: 10, thin: [0.14, 0.24], thick: [0.26, 0.62] } },
    { sheet: "#17375c", back: "#0c1c30", line: "#8fb8dc", ink: "#5f8db8" },
    { sheet: "#dbe5ec", back: "#bccddb", line: "#4f86b5", ink: "#6d9cc4" }),
  both("plain", "Plain",
    { print: ON_DESK, fade: 1.6 },
    { sheet: "#2b2d34", back: "#141519", line: "#2b2d34", ink: "#4d515c" },
    { sheet: "#f3f2ef", back: "#dfdedb", line: "#f3f2ef", ink: "#b9b8b3" }),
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
