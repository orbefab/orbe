// The trial's own switch between the two ways to try a build. It goes when one is picked.
import { useSyncExternalStore } from "react";

/** `together` keeps one view, and `modes` splits looking from trying. */
export type Way = "together" | "modes";

const listeners = new Set<() => void>();
let current: Way | undefined;

export function way(): Way {
  current ??= typeof window !== "undefined" && new URLSearchParams(window.location.search).get("way") === "modes" ? "modes" : "together";
  return current;
}

export function setWay(next: Way): void {
  current = next;
  for (const listener of listeners) listener();
}

export function useWay(): Way {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, way);
}
