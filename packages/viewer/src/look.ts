// The looks the page can draw a scene in, and the parts of a look that a trial can turn on alone.
import { useSyncExternalStore } from "react";

/** One thing a look changes. */
export type Trait = "aa" | "light" | "contact" | "finish" | "edges" | "tone" | "floor" | "camera" | "boards";
export type LookId = "now" | "studio" | "bench" | "drawn";
export type Theme = "dark" | "light";
/** How much the computer can draw: `full` with a graphics chip, `lite` without one. */
export type Tier = "full" | "lite";

export interface Look {
  readonly id: LookId;
  readonly theme: Theme;
  readonly tier: Tier;
  readonly traits: ReadonlySet<Trait>;
}

const ALL: readonly Trait[] = ["aa", "light", "contact", "finish", "edges", "tone", "floor", "camera", "boards"];

/** What a stage is lit and floored with, in one theme. Colours are sRGB. */
export interface Stage {
  /** The page behind the floor, and the colour the floor fades into. */
  readonly ground: string;
  /** The floor under the board, where the light falls. */
  readonly floor: string;
  /** Lines printed on the floor, or undefined for none. */
  readonly line?: string;
  readonly key: { readonly colour: string; readonly strength: number; readonly from: readonly [number, number, number]; readonly soft: number };
  /** How strongly the room lights every surface. */
  readonly room: number;
  /** The shadow's depth on the floor, 0 to 1. */
  readonly shade: number;
}

export const STAGES: Readonly<Record<Exclude<LookId, "now">, Readonly<Record<Theme, Stage>>>> = {
  studio: {
    dark: { ground: "#121317", floor: "#33363e", key: { colour: "#fffaf3", strength: 1.75, from: [-0.62, 1, 0.12], soft: 5 }, room: 0.62, shade: 0.8 },
    light: { ground: "#e4e3df", floor: "#f3f2ef", key: { colour: "#fffaf3", strength: 1.55, from: [-0.62, 1, 0.12], soft: 5 }, room: 0.74, shade: 0.5 },
  },
  bench: {
    dark: { ground: "#543d2b", floor: "#2b343d", line: "#71828f", key: { colour: "#fff6ea", strength: 2.1, from: [-0.95, 1, -0.35], soft: 6 }, room: 0.5, shade: 0.75 },
    light: { ground: "#d6c2a2", floor: "#5b6b78", line: "#b4c2cc", key: { colour: "#fff6e8", strength: 1.8, from: [-0.95, 1, -0.35], soft: 6 }, room: 0.7, shade: 0.6 },
  },
  drawn: {
    dark: { ground: "#1b1e26", floor: "#1b1e26", line: "#2d323e", key: { colour: "#ffffff", strength: 1, from: [-0.6, 1, 0.3], soft: 1.5 }, room: 0, shade: 0.55 },
    light: { ground: "#f4efe4", floor: "#f4efe4", line: "#ded6c4", key: { colour: "#ffffff", strength: 1, from: [-0.6, 1, 0.3], soft: 1.5 }, room: 0, shade: 0.2 },
  },
};

export const stageOf = (look: Look): Stage => STAGES[look.id === "now" ? "studio" : look.id][look.theme];

function query(): Look {
  if (typeof window === "undefined") return { id: "now", theme: "dark", tier: "full", traits: new Set() };
  const params = new URLSearchParams(window.location.search);
  const id = (params.get("look") ?? "now") as LookId;
  const only = params.get("traits");
  const without = params.get("without")?.split(",") ?? [];
  const traits = only !== null ? (only.split(",").filter(Boolean) as Trait[]) : id === "now" ? [] : ALL;
  return {
    id,
    theme: params.get("theme") === "light" ? "light" : "dark",
    tier: params.get("tier") === "lite" ? "lite" : params.get("tier") === "full" ? "full" : hasChip() ? "full" : "lite",
    traits: new Set(traits.filter((trait) => !without.includes(trait))),
  };
}

/** Whether a graphics chip draws the page, by the name the browser gives its renderer. */
function hasChip(): boolean {
  const gl = document.createElement("canvas").getContext("webgl2");
  if (gl === null) return true;
  const info = gl.getExtension("WEBGL_debug_renderer_info");
  const name = String(gl.getParameter(info?.UNMASKED_RENDERER_WEBGL ?? gl.RENDERER));
  gl.getExtension("WEBGL_lose_context")?.loseContext();
  return !/swiftshader|llvmpipe|softpipe|software|basic render/i.test(name);
}

let current: Look | undefined;
const listeners = new Set<() => void>();

export function look(): Look {
  current ??= query();
  return current;
}

export function setLook(next: { id?: LookId; theme?: Theme }): void {
  const id = next.id ?? look().id;
  current = { ...look(), ...next, id, traits: new Set(id === "now" ? [] : ALL) };
  for (const listener of listeners) listener();
}

export function useLook(): Look {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, look);
}
