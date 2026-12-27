// Full screen on a touch screen: the view fills the window, one finger turns it and two pan and
// zoom. The view stays where it is in the page's tree, so the session and the camera go on.

import { ExternalLink, Maximize, Minimize } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";

/** What the button does: turns full screen on and off, or opens the Block's own page. */
export type Full = { readonly on: boolean; readonly toggle: () => void } | { readonly on: false; readonly href: string };

const marked = () => (window.history.state as { orbeFull?: boolean } | null)?.orbeFull === true;
const mark = (orbeFull: boolean) => ({ ...(window.history.state as object | null), orbeFull });

/** Takes every element around `box` out of reach, and gives back what undoes it. */
function hideAround(box: HTMLElement): () => void {
  const hidden: HTMLElement[] = [];
  for (let at = box; at.parentElement !== null && at !== document.body; at = at.parentElement) {
    for (const other of at.parentElement.children) {
      if (other === at || !(other instanceof HTMLElement) || other.inert) continue;
      other.inert = true;
      hidden.push(other);
    }
  }
  return () => {
    for (const other of hidden) other.inert = false;
  };
}

/** Full screen for the view in `box`, or null where the browser has no way to show it. On its own
 * page the view fills the window from the browser's top layer, and an entry in the history makes the
 * phone's back gesture leave it. A frame cannot fill the window around it, so there it is the
 * browser's own full screen, or else a link to `page`. */
export function useFull(box: HTMLElement | null, page: string | undefined): Full | null {
  const [on, setOn] = useState(false);
  const leaving = useRef(false);
  const framed = window.self !== window.top;
  useEffect(() => {
    if (page === undefined || box === null) return;
    // A page loaded again starts out of full screen.
    if (!framed && marked()) window.history.replaceState(mark(false), "");
    const follow = () => {
      leaving.current = false;
      setOn(framed ? document.fullscreenElement === box : marked());
    };
    window.addEventListener("popstate", follow);
    document.addEventListener("fullscreenchange", follow);
    return () => {
      window.removeEventListener("popstate", follow);
      document.removeEventListener("fullscreenchange", follow);
    };
  }, [box, framed, page]);
  useLayoutEffect(() => {
    if (!on || framed || box === null) return;
    const root = document.documentElement;
    const show = hideAround(box);
    root.style.overflow = "hidden";
    box.popover = "manual";
    box.showPopover();
    return () => {
      box.popover = null;
      root.style.overflow = "";
      show();
      // The view went away while it filled the window, so its entry goes too.
      if (marked()) window.history.back();
    };
  }, [box, framed, on]);

  if (page === undefined || box === null) return null;
  if (framed) {
    if (!document.fullscreenEnabled) return { on: false, href: page };
    return { on, toggle: () => void (on ? document.exitFullscreen() : box.requestFullscreen()).catch(() => {}) };
  }
  if (typeof box.showPopover !== "function") return null;
  return {
    on,
    toggle: () => {
      if (!on) {
        window.history.pushState(mark(true), "");
        setOn(true);
      } else if (!leaving.current) {
        // A second tap before the browser has gone back would leave the page.
        leaving.current = true;
        window.history.back();
      }
    },
  };
}

/** The view's own box in full screen, clear of a notch and of the browser's bars. The stage's colour
 * fills what is left. */
export const FULL_BOX =
  "fixed [inset:env(safe-area-inset-top)_env(safe-area-inset-right)_env(safe-area-inset-bottom)_env(safe-area-inset-left)] m-0 size-auto max-h-none max-w-none border-0 p-0 backdrop:bg-(--stage)";

/** The button in the bar that goes in and out, at the same place both times. */
export function FullButton({ full, className }: { full: Full; className: string }) {
  if ("href" in full) {
    return (
      <a aria-label="Open the Block's page" className={className} data-testid="full" href={full.href} rel="noopener" target="_blank" title="Open the Block's page">
        <ExternalLink aria-hidden="true" className="size-[1.125rem]" />
      </a>
    );
  }
  const name = full.on ? "Leave full screen" : "Full screen";
  const Icon = full.on ? Minimize : Maximize;
  return (
    <button aria-label={name} className={className} data-testid="full" onClick={full.toggle} title={name} type="button">
      <Icon aria-hidden="true" className="size-5" />
    </button>
  );
}
