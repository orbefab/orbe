import { useEffect, useState } from "react";

/** True when the user asked the OS to reduce motion. SSR-safe (defaults false). */
export function usePrefersReducedMotion(): boolean {
  const [reduced, setReduced] = useState(false);
  // biome-ignore lint/plugin/no-use-effect: hook encapsulates external sync
  useEffect(() => {
    if (typeof window === "undefined" || !window.matchMedia) {
      return;
    }
    const mq = window.matchMedia("(prefers-reduced-motion: reduce)");
    const update = () => setReduced(mq.matches);
    update();
    mq.addEventListener("change", update);
    return () => mq.removeEventListener("change", update);
  }, []);
  return reduced;
}
