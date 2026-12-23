import { useEffect } from "react";

/** Opens the `<details>` whose id is `id` when the page's address ends in `#id`. */
export function useOpenOnHash(id: string): void {
  useEffect(() => {
    const open = () => {
      if (window.location.hash === `#${id}`) document.getElementById(id)?.setAttribute("open", "");
    };
    open();
    window.addEventListener("hashchange", open);
    return () => window.removeEventListener("hashchange", open);
  }, [id]);
}
