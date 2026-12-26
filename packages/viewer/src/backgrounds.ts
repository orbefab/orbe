// What lies under and around a build, and the light on it. Each background is a list of values, so
// one more needs no drawing code. The parts and the camera stay as they are on each.
import { useSyncExternalStore } from "react";
import { storedWord } from "./stored";

/** What is printed on a mat, such as a name in its corner. */
export interface Print {
  /** An SVG path in mm, with +X to the right and +Y toward the front. */
  readonly path: string;
  readonly colour: string;
  /** The corner of the mat the path starts from: -1 left or back, 1 right or front. */
  readonly corner: readonly [x: -1 | 1, y: -1 | 1];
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
  /** A mat or a sheet under the build, and how round its corners are, in mm. */
  readonly mat?: { readonly colour: string; readonly corner: number; readonly prints?: readonly Print[] };
  /** Lines on the mat, or on the desk when there is no mat: one each `cell` mm, and a bold one each
   * `bold` cells. `thin` and `thick` are a line's width in mm and how strong it is. */
  readonly lines?: {
    readonly colour: string;
    readonly cell: number;
    readonly bold: number;
    readonly thin: readonly [mm: number, strength: number];
    readonly thick: readonly [mm: number, strength: number];
  };
  /** The lamp that casts the shadow. */
  readonly lamp: number;
  /** The light from all around: its colour from above and from below, and how strong it is. */
  readonly room: readonly [above: string, below: string, strength: number];
}

const MAT_LINES = { cell: 10, bold: 5, thin: [0.16, 0.3], thick: [0.3, 0.62] } as const;

export const BACKGROUNDS = [
  {
    id: "bench", name: "Bench", theme: "dark", desk: "#6b4d36", back: "#1f1610", fade: 0.42, wood: 1,
    mat: { colour: "#35404a", corner: 5 }, lines: { ...MAT_LINES, colour: "#8398a7" },
    lamp: 2.1, room: ["#eef2ff", "#4a4038", 1.25],
  },
  {
    id: "oak", name: "Oak bench", theme: "light", desk: "#dcc7a5", back: "#c3ad8b", fade: 0.35, wood: 0.55,
    mat: { colour: "#5f7080", corner: 5 }, lines: { ...MAT_LINES, colour: "#bccad5" },
    lamp: 2, room: ["#f6f7ff", "#a39a8e", 1.5],
  },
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
  {
    id: "paper", name: "Graph paper", theme: "light", desk: "#cfae83", back: "#b08c62", fade: 0.4, wood: 0.7,
    mat: { colour: "#f4f2e8", corner: 1 }, lines: { colour: "#6fa3b8", cell: 5, bold: 10, thin: [0.14, 0.34], thick: [0.22, 0.75] },
    lamp: 1.8, room: ["#fbfaff", "#a89c8c", 1.6],
  },
] as const satisfies readonly Background[];

/** The one a page starts with, until a person picks another. */
const FIRST = { dark: "bench", light: "oak" } as const;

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

/** The one a person picked, else the one for the page: light or dark as the class on `<html>` says,
 * and with neither class as the device is. */
export function background(): Background {
  const { classList } = document.documentElement;
  const light = classList.contains("light") || (!classList.contains("dark") && lightDevice().matches);
  return picked ?? (named(light ? FIRST.light : FIRST.dark) as Background);
}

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
