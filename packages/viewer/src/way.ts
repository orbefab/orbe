// The trial's own switch. It goes when one way is picked.
import { useSyncExternalStore } from "react";

export interface Ways {
  /** Before the agent wrote steps: no Build, or a Build that says how to get them. */
  readonly empty: "hide" | "say";
}

const listeners = new Set<() => void>();
let current: Ways = { empty: "say" };

export function setWays(next: Ways): void {
  if (next.empty === current.empty) return;
  current = next;
  for (const listener of listeners) listener();
}

export function useWays(): Ways {
  const now = () => current;
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, now, now);
}
