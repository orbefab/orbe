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

/** True while nobody can see the page: its tab is hidden, or it is a frame that its page scrolled away. */
export function useUnseen(): boolean {
  const hidden = useHidden();
  const [away, setAway] = useState(false);
  useEffect(() => {
    // With no root of its own, an observer in a frame measures against the window the person looks at.
    if (window.parent === window) return;
    const observer = new IntersectionObserver((entries) => setAway(entries.at(-1)?.isIntersecting === false));
    observer.observe(document.body);
    return () => observer.disconnect();
  }, []);
  return hidden || away;
}
