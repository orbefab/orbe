// What lies under and around a build, and the light on it. Each background is a list of values, so
// one more needs no drawing code. The parts, their materials and the camera stay as they are.
import { useSyncExternalStore } from "react";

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
  /** Dots where the lines would cross, in place of the lines. */
  readonly dots?: boolean;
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
  readonly lines?: Lines;
  readonly key: { readonly colour: string; readonly strength: number; readonly from: readonly [number, number, number]; readonly soft: number };
  readonly room: Room;
  /** How strongly the room lights every surface. */
  readonly roomLight: number;
  /** How deep the lamp's shadow is on the desk, 0 to 1. */
  readonly shade: number;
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

export const BACKGROUNDS: readonly Background[] = [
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

const named = (id: string | null): Background | undefined => BACKGROUNDS.find((each) => each.id === id);

/** The one in the address, else the one this browser kept, else the one that suits the device. */
function first(): Background {
  let kept: string | null = null;
  try {
    kept = window.localStorage.getItem(KEY);
  } catch {
    // A private window keeps nothing.
  }
  const light = typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: light)").matches;
  return named(new URLSearchParams(window.location.search).get("background")) ?? named(kept) ?? (named(light ? "oak" : "bench") as Background);
}

export function background(): Background {
  current ??= first();
  return current;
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
  for (const listener of listeners) listener();
}

export function useBackground(): Background {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, background);
}
