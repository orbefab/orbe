// The looks the page can draw a scene in, and the parts of a look that can be turned on alone.
import { useSyncExternalStore } from "react";
import type { Background, Room } from "./backgrounds";

/** One thing a look changes. */
export type Trait = "aa" | "light" | "contact" | "finish" | "edges" | "tone" | "floor" | "camera" | "boards";
export type LookId = "now" | "made" | "drawn";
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

/** What the drawn look stands on, in each theme. Its light has no room, as it paints flat colours. */
const DRAWN_KEY = { colour: "#ffffff", strength: 1, from: [-0.6, 1, 0.3], soft: 1.5 } as const;
const DARK_ROOM: Room = { up: "#000000", side: "#000000", down: "#000000", lamps: [] };
const DOTS = { cell: 10, bold: 5, thin: [0.84, 1], thick: [0, 0], as: "dots" } as const;
export const DRAWN: Readonly<Record<Theme, Background>> = {
  dark: { id: "drawn", name: "Drawn", theme: "dark", back: "#1b1e26", desk: "#1b1e26", fade: 0, lines: { ...DOTS, colour: "#2d323e" }, key: DRAWN_KEY, room: DARK_ROOM, roomLight: 0, shade: 0.55 },
  light: { id: "drawn", name: "Drawn", theme: "light", back: "#f4efe4", desk: "#f4efe4", fade: 0, lines: { ...DOTS, colour: "#ded6c4" }, key: DRAWN_KEY, room: DARK_ROOM, roomLight: 0, shade: 0.2 },
};

function query(): Look {
  if (typeof window === "undefined") return { id: "now", theme: "dark", tier: "full", traits: new Set() };
  const params = new URLSearchParams(window.location.search);
  const asked = params.get("look") ?? "now";
  const id: LookId = asked === "now" || asked === "drawn" ? asked : "made";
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
