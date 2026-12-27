import { useEffect, useState, useSyncExternalStore } from "react";

const subscribe = (changed: () => void) => {
  document.addEventListener("visibilitychange", changed);
  return () => document.removeEventListener("visibilitychange", changed);
};

/** True while the browser shows another tab in front of the page, or its window is minimised. */
export function useHidden(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => document.visibilityState === "hidden",
    () => false,
  );
}

/** True while nobody can see the page: its tab is hidden, or it is in a frame that is off the screen. */
export function useUnseen(): boolean {
  const hidden = useHidden();
  const [away, setAway] = useState(false);
  useEffect(() => {
    if (window.parent === window) return;
    // In a frame, an observer with no root of its own measures against the window the person looks at.
    const observer = new IntersectionObserver((entries) => setAway(entries.at(-1)?.isIntersecting === false));
    observer.observe(document.body);
    return () => observer.disconnect();
  }, []);
  return hidden || away;
}
