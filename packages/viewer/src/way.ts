// The trial's own switches. They go when one of each is picked.
import { useSyncExternalStore } from "react";

export interface Ways {
  /** One view to see the circuit and work it, or one for each. */
  readonly views: "together" | "separate";
  /** Before the agent wrote steps: no Build, or a Build that says how to get them. */
  readonly empty: "hide" | "say";
  /** What a Block's page and an embed open on, with a view for each. */
  readonly opens: "look" | "try";
}

const listeners = new Set<() => void>();
let current: Ways | undefined;

export function ways(): Ways {
  const params = typeof window === "undefined" ? new URLSearchParams() : new URLSearchParams(window.location.search);
  current ??= {
    views: params.get("views") === "separate" ? "separate" : "together",
    empty: params.get("empty") === "hide" ? "hide" : "say",
    opens: params.get("opens") === "look" ? "look" : "try",
  };
  return current;
}

export function setWays(next: Partial<Ways>): void {
  const now = ways();
  if (Object.entries(next).every(([key, value]) => now[key as keyof Ways] === value)) return;
  current = { ...now, ...next };
  for (const listener of listeners) listener();
}

export function useWays(): Ways {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, ways, ways);
}
