import { cn } from "@orbe/brand/classes";
import { Ring } from "@orbe/brand/mark";
import { buildTab, type Tab, type View, ViewTabs } from "@orbe/viewer/views";
import { useWays } from "@orbe/viewer/way";
import { type ReactNode, useEffect, useRef, useState } from "react";
import type { SourceFile } from "../circuit";
import { CopyButton } from "./copy-button";

const FOCUS_LIGHT = "outline-offset-3 focus-visible:outline-3 focus-visible:outline-screen-foreground";

const CODE = { id: "code", label: "Code" } as const;

/** What the live view inside the window needs to share the window's one row. */
export interface Shown {
  readonly view: View;
  readonly onView: (view: View) => void;
  readonly onTabs: (tabs: readonly Tab<View>[]) => void;
}

/** orbe's window: the live circuit, with its sketch, scene and test one tap away. The files are in
 * the page's HTML, and with no script they show under the picture. */
export function CircuitStage({ sources, steps = false, tries = false, children }: { sources: readonly SourceFile[]; /** The Block has building steps. */ steps?: boolean; /** It has something a hand can work. */ tries?: boolean; children: (shown: Shown) => ReactNode }) {
  const { views, opens } = useWays();
  const together = views === "together";
  const [asked, setView] = useState<View | "code">(tries ? opens : "look");
  // One view for both has the tab of the first.
  const view = together && asked === "try" ? "look" : asked;
  // The row stands whole from the start. The live view then says how far the person is with the steps.
  const [tabs, setTabs] = useState<readonly Tab<View>[]>(() => [
    { id: "look", label: together ? "Circuit" : "Look" },
    ...(steps ? [buildTab({ steps: "ready", step: 0, of: 0, done: false, open: false })] : []),
    ...(tries && !together ? [{ id: "try", label: "Try" } as const] : []),
  ]);
  // A frame on another page sends a person here to build.
  useEffect(() => {
    if (new URLSearchParams(window.location.search).get("view") === "build") setView("build");
  }, []);
  // The live view stays as it was under the code.
  const last = useRef<View>("look");
  if (view !== "code") last.current = view;
  const code = view === "code";
  const [path, setPath] = useState(sources[0]?.path ?? "");
  return (
    <div
      className="scheme-dark flex h-105 min-w-0 flex-col overflow-hidden rounded-[20px] bg-screen text-screen-foreground shadow-[0_16px_44px_rgba(10,14,25,0.14),0_0_0_1px_var(--border)] lg:h-full lg:min-h-[560px]"
      data-nojs-tall=""
    >
      <div className="flex flex-none flex-wrap items-center gap-2 whitespace-nowrap py-2.5 pr-2.5 pl-[18px] font-semibold text-[14.5px] max-[359px]:gap-1.5 max-[359px]:pl-3 lg:py-3.5 lg:pr-3.5 lg:pl-5">
        <Ring className="size-[23px] flex-none" />
        <span className={cn(tabs.length > 1 && "max-sm:sr-only")}>Live in orbe</span>
        <div className="ml-auto" data-js>
          <ViewTabs<View | "code"> pick={setView} tabs={[...tabs, CODE]} view={view} />
        </div>
      </div>
      <div className={cn("min-h-0 flex-1", code && "hidden")} data-testid="view-preview-panel">
        {children({ view: view === "code" ? last.current : view, onView: setView, onTabs: setTabs })}
      </div>
      <div className={cn("flex min-h-0 flex-1 flex-col", !code && "hidden")} data-nojs data-testid="view-code-panel">
        <nav aria-label="Files" className="flex flex-none gap-0.5 overflow-x-auto border-screen-border border-b px-2.5 pb-2" data-js>
          {sources.map((source) => (
            <button
              aria-pressed={source.path === path}
              className={cn(
                "cursor-pointer whitespace-nowrap rounded-[10px] px-2.5 py-[5px] font-medium font-mono text-[13.5px] text-screen-muted hover:text-screen-foreground aria-pressed:bg-[#2b2e37] aria-pressed:text-screen-foreground",
                FOCUS_LIGHT,
                "-outline-offset-3",
              )}
              data-testid="code-file-tab"
              key={source.path}
              onClick={() => setPath(source.path)}
              type="button"
            >
              {source.path.split("/").pop()}
            </button>
          ))}
        </nav>
        {sources.map((source) => (
          <div
            className={cn("relative min-h-0 flex-1", source.path !== path && "hidden")}
            data-copy-root
            data-nojs
            data-path={source.path}
            data-testid="code-file"
            key={source.path}
          >
            <p className="hidden px-[18px] pt-3.5 font-medium font-mono text-[13.5px]" data-nojs>
              {source.path}
            </p>
            <pre
              className={cn("h-full overflow-auto px-[18px] pt-3.5 pb-14 font-medium font-mono text-[13px] leading-[1.6]", FOCUS_LIGHT, "-outline-offset-3")}
              data-copy-text
              tabIndex={0}
            >
              {source.text}
            </pre>
            <CopyButton className="absolute right-3.5 bottom-3.5" text={source.text} />
          </div>
        ))}
      </div>
    </div>
  );
}
