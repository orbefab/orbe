import { type ComponentProps, useEffect, useRef, useState } from "react";

const RETRY_MS = 1000;

/** A lazy picture that tries again once when it fails to load, as on a connection that drops. */
export function Picture(props: ComponentProps<"img">) {
  const ref = useRef<HTMLImageElement>(null);
  const timer = useRef(0);
  const [retried, setRetried] = useState(false);

  const retry = () => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setRetried(true), RETRY_MS);
  };

  useEffect(() => {
    // It may have failed before the page was ready to hear of it.
    if (ref.current?.complete && ref.current.naturalWidth === 0) {
      retry();
    }
    return () => window.clearTimeout(timer.current);
  }, []);

  // A new key makes a new element, which loads afresh. `loading` comes before `src`, so a
  // browser that reads them in order does not load it at once.
  return (
    <img key={retried ? "again" : "first"} loading="lazy" onError={retried ? undefined : retry} ref={ref} {...props} />
  );
}
