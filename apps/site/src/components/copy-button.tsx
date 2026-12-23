import { cn } from "@orbe/brand/classes";
import { useRef, useState } from "react";

/** Copies `text`. The label reads Copied after it works. When the clipboard is missing or refuses
 * the write, the visible text is selected and the label says so. */
export function CopyButton({ text, className }: { text: string; className?: string }) {
  const [status, setStatus] = useState<"idle" | "copied" | "failed">("idle");
  const timer = useRef<number | undefined>(undefined);
  const failed = status === "failed";
  const copied = status === "copied";
  const mark = (next: "idle" | "copied" | "failed") => {
    window.clearTimeout(timer.current);
    setStatus(next);
    if (next === "copied") timer.current = window.setTimeout(() => setStatus("idle"), 1200);
  };
  return (
    <button
      aria-label={failed ? "Couldn't copy. The text is selected." : undefined}
      className={cn(
        "flex-none cursor-pointer rounded-full bg-[#2b2e37] px-[15px] pt-1.5 pb-[7px] font-semibold text-[14.5px] text-screen-foreground leading-normal outline-offset-3 hover:bg-screen-lift focus-visible:outline-3 focus-visible:outline-screen-foreground",
        className,
      )}
      data-copy-state={copied ? "copied" : failed ? "failed" : "idle"}
      data-js
      data-testid="copy"
      onClick={(event) => {
        const button = event.currentTarget;
        const fail = () => {
          const root = button.closest("[data-copy-root]");
          const node = root?.querySelector("[data-copy-text]");
          const selection = window.getSelection();
          if (node instanceof HTMLElement && selection !== null) {
            const range = document.createRange();
            range.selectNodeContents(node);
            selection.removeAllRanges();
            selection.addRange(range);
          }
          mark("failed");
        };
        try {
          const clipboard = navigator.clipboard;
          if (clipboard?.writeText === undefined) throw new Error("clipboard unavailable");
          void Promise.resolve(clipboard.writeText(text)).then(
            () => mark("copied"),
            () => fail(),
          );
        } catch {
          fail();
        }
      }}
      type="button"
    >
      {copied ? "Copied" : failed ? "Couldn't copy" : "Copy"}
    </button>
  );
}
