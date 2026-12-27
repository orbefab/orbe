// The views of one build and the row of tabs between them. A page that has a row of its own, such as
// a Block's page, draws this one with its own views in it, and the viewer then draws none. It holds
// no three.js, so a page can draw the row before the 3D view has loaded.

import { ArrowUpRight, Check } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useRef } from "react";

/** Seeing what the circuit does, building it by hand, and working it as a hand would. */
export type View = "look" | "build" | "try";

/** What a project has of building steps. `new` is ready and not looked at yet, and `old` were written
 * for a circuit that has changed since. */
export type Steps = "none" | "ready" | "new" | "old";

export interface Tab<T extends string = string> {
  readonly id: T;
  readonly label: string;
  readonly mark?: ReactNode;
  /** What a screen reader adds to the label. */
  readonly says?: string;
  /** Nothing is there yet, though the tab says what comes. */
  readonly faint?: boolean;
  /** It opens another page, as a frame too small for the view must. */
  readonly href?: string;
}

/** Where a person is with the steps, as the Build tab says it from another view. */
export function buildTab({ steps, step, of, done, open, href }: { steps: Steps; step: number; of: number; done: boolean; open: boolean; href?: string }): Tab<"build"> {
  const tab = { id: "build", label: "Build" } as const;
  if (steps === "none") return { ...tab, faint: true, says: ", no steps yet" };
  if (steps === "old") return { ...tab, faint: true, says: ", the steps no longer fit", mark: <i aria-hidden="true" className="size-2 rounded-full bg-[#e0a526]" /> };
  if (href !== undefined) return { ...tab, href, mark: <ArrowUpRight aria-hidden="true" className="-mr-1 size-4 opacity-70" /> };
  if (steps === "new" && !open) return { ...tab, says: ", new steps", mark: <i aria-hidden="true" className="orbe-news size-2 rounded-full bg-[var(--brand)]" /> };
  if (open) return tab;
  if (done) return { ...tab, says: ", all steps done", mark: <Check aria-hidden="true" className="-mr-0.5 size-3.5 opacity-70" strokeWidth={3} /> };
  if (step > 0) return { ...tab, says: `, step ${step} of ${of}`, mark: <span aria-hidden="true" className="font-medium text-[0.9em] tabular-nums opacity-75">{`${step}/${of}`}</span> };
  return tab;
}

const TAB =
  "flex min-h-8 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-full px-[13px] font-semibold text-[var(--screen-muted)] no-underline outline-offset-2 hover:text-[var(--screen-foreground)] focus-visible:outline-3 focus-visible:outline-[var(--screen-foreground)] aria-selected:bg-[var(--screen-lift)] aria-selected:text-[var(--screen-foreground)] max-[359px]:px-2.5";

/** The row. Left and right go between its tabs, and one alone is no choice, so it is no row. */
export function ViewTabs<T extends string>({ tabs, view, pick, className = "" }: { tabs: readonly Tab<T>[]; view: T; pick: (view: T) => void; className?: string }) {
  const row = useRef<HTMLDivElement>(null);
  if (tabs.length < 2) return null;
  const onKeyDown = (event: KeyboardEvent) => {
    const by = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    const all = [...(row.current?.querySelectorAll<HTMLElement>("[role=tab]") ?? [])];
    const at = all.indexOf(document.activeElement as HTMLElement);
    if (by === 0 || at < 0) return;
    const next = all[(at + by + all.length) % all.length];
    next?.focus();
    if (next instanceof HTMLButtonElement) next.click();
    event.preventDefault();
    event.stopPropagation();
  };
  return (
    <div aria-label="View" className={`flex w-max shrink-0 rounded-full bg-[var(--orbe-tabs,#1f2229)] p-1 text-[14.5px] leading-none ${className}`} data-testid="views" onKeyDown={onKeyDown} ref={row} role="tablist">
      {tabs.map(({ id, label, mark, says, faint, href }) => {
        const on = id === view;
        const inside = (
          <>
            <span className={faint === true && !on ? "opacity-60" : ""}>{label}</span>
            {mark}
            {says === undefined ? null : <span className="sr-only">{says}</span>}
          </>
        );
        return href === undefined ? (
          <button aria-selected={on} className={TAB} data-testid={`view-${id}`} key={id} onClick={() => pick(id)} role="tab" tabIndex={on ? 0 : -1} type="button">
            {inside}
          </button>
        ) : (
          <a aria-selected={false} className={TAB} data-testid={`view-${id}`} href={href} key={id} rel="noopener" role="tab" tabIndex={-1} target="_blank">
            {inside}
          </a>
        );
      })}
    </div>
  );
}
