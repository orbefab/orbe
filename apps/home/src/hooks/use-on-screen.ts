import { type RefObject, useEffect, useState } from "react";

/** True while the element is on screen and the page is the one in front. */
export function useOnScreen(ref: RefObject<HTMLElement | null>, threshold = 0): boolean {
  const [onScreen, setOnScreen] = useState(false);

  useEffect(() => {
    const element = ref.current;
    if (!element) {
      return;
    }
    let inView = false;
    const update = () => setOnScreen(inView && !document.hidden);
    const observer = new IntersectionObserver(
      (entries) => {
        inView = entries.at(-1)?.isIntersecting ?? false;
        update();
      },
      { threshold },
    );
    observer.observe(element);
    document.addEventListener("visibilitychange", update);
    return () => {
      observer.disconnect();
      document.removeEventListener("visibilitychange", update);
    };
  }, [ref, threshold]);

  return onScreen;
}
