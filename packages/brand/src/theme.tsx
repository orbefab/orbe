import { Moon, Sun } from "lucide-react";
import { cn, FOCUS } from "./classes";

/** What a phone's browser paints around the page: --background in styles.css. */
const COLORS = { light: "#f4f4f1", dark: "#111216" };

/**
 * Puts the visitor's own choice on the page's root, as the class `light` or `dark`. The choice is in
 * localStorage under `theme`, which every page on orbefab.com reads. With no choice there is no class,
 * and styles.css follows the system. It runs before the first paint.
 */
const SCRIPT = `(() => {
  const root = document.documentElement;
  const colors = ${JSON.stringify(COLORS)};
  const meta = document.createElement("meta");
  meta.name = "theme-color";
  const show = (theme) => {
    root.classList.remove("light", "dark");
    if (!Object.hasOwn(colors, theme)) return meta.remove();
    root.classList.add(theme);
    meta.content = colors[theme];
    document.head.prepend(meta);
  };
  const change = (theme) => {
    const still = document.createElement("style");
    still.textContent = "*,*::before,*::after{transition:none!important}";
    document.head.append(still);
    show(theme);
    getComputedStyle(document.body).color;
    setTimeout(() => still.remove(), 1);
  };
  try {
    show(localStorage.getItem("theme"));
  } catch {}
  addEventListener("storage", (event) => event.key === "theme" && change(event.newValue));
  addEventListener("orbefab:theme", ({ detail }) => {
    change(detail);
    try {
      localStorage.setItem("theme", detail);
    } catch {}
  });
})()`;

/** Goes in the page's head. Without JavaScript it hides what is marked `data-js`. */
export function ThemeHead() {
  return (
    <>
      <meta content={COLORS.light} media="(prefers-color-scheme: light)" name="theme-color" />
      <meta content={COLORS.dark} media="(prefers-color-scheme: dark)" name="theme-color" />
      <script dangerouslySetInnerHTML={{ __html: SCRIPT }} />
      <noscript>
        <style>{"[data-js]{display:none!important}"}</style>
      </noscript>
    </>
  );
}

/** The button for light and dark. It needs ThemeHead. */
export function ThemeSwitch({ className }: { className?: string }) {
  return (
    <button
      aria-label="Switch between light and dark"
      className={cn(
        "inline-flex size-10 cursor-pointer items-center justify-center rounded-full shadow-[inset_0_0_0_1.5px_currentColor] hover:bg-foreground/8",
        FOCUS,
        className,
      )}
      data-js
      onClick={() => {
        const now = getComputedStyle(document.documentElement).colorScheme;
        window.dispatchEvent(new CustomEvent("orbefab:theme", { detail: now === "dark" ? "light" : "dark" }));
      }}
      type="button"
    >
      <Sun aria-hidden="true" className="hidden size-[18px] dark:block" />
      <Moon aria-hidden="true" className="size-[18px] dark:hidden" />
    </button>
  );
}
