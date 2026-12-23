import { cn, COLUMN, FOCUS } from "@orbe/brand/classes";
import { Footer } from "@orbe/brand/footer";
import { Header } from "@orbe/brand/header";
import { DOCS, FOOTER, GITHUB, MENU } from "@orbe/brand/links";
import { useRouterState } from "@tanstack/react-router";
import type { ComponentProps, ReactNode } from "react";
import { CopyButton } from "../components/copy-button";
import { at, sitePath } from "../paths";

/** The menu's page that is open. A Block's page and a part's page are in their list's. */
function currentOf(pathname: string): string | undefined {
  const path = sitePath(pathname);
  if (path === "/blocks" || path.startsWith("/blocks/")) return at.blocks;
  if (path === "/parts" || path.startsWith("/parts/")) return at.parts;
  return path === "/" || path === "" ? DOCS : undefined;
}

/** Every page: orbefab.com's menu, the page in its column, and orbefab.com's footer. */
export function Shell({ children }: { children: ReactNode }) {
  const pathname = useRouterState({ select: (state) => state.location.pathname });
  return (
    <div className="flex min-h-screen flex-col overflow-x-clip text-[17px] leading-normal">
      <Header current={currentOf(pathname)} github={GITHUB} home="/" links={MENU} />
      <main className={cn(COLUMN, "min-w-0 flex-1 pt-5 pb-[84px] lg:pt-11 lg:pb-[120px]")}>{children}</main>
      <Footer lists={FOOTER} />
    </div>
  );
}

/** A link inside text. */
export const LINK = cn(
  "underline decoration-[color-mix(in_srgb,currentColor_45%,transparent)] underline-offset-3 hover:decoration-current",
  FOCUS,
);

/** A card, or a table's frame. */
export const CARD = "rounded-[20px] bg-card shadow-[inset_0_0_0_1px_var(--border)]";

export const CARD_LINK = cn(CARD, "hover:shadow-[inset_0_0_0_1.5px_var(--muted-foreground)]", FOCUS);

/** One card with a row for each thing in it. Its edge is drawn over the rows. */
export const ROWS =
  "relative overflow-hidden rounded-[20px] bg-card after:pointer-events-none after:absolute after:inset-0 after:rounded-[inherit] after:shadow-[inset_0_0_0_1px_var(--border)] [&>*+*]:border-t";

export function PageTitle({ className, ...props }: ComponentProps<"h1">) {
  return (
    <h1
      className={cn("wrap-anywhere font-[650] text-[33px] leading-[1.05] tracking-[-0.035em] lg:text-[44px]", className)}
      {...props}
    />
  );
}

export function Lead({ className, ...props }: ComponentProps<"p">) {
  return <p className={cn("mt-3 max-w-[760px] text-[17px] text-muted-foreground lg:text-lg", className)} {...props} />;
}

/** Where a Block or a part is among its kind, over its title. */
export function Crumb({ list, group }: { list: { href: string; label: string }; group: { href: string; label: string } }) {
  return (
    <p className="mb-1.5 text-[15px] text-muted-foreground">
      <a className={cn("hover:text-foreground", FOCUS)} href={list.href}>
        {list.label}
      </a>{" "}
      /{" "}
      <a className={cn("hover:text-foreground", FOCUS)} href={group.href}>
        {group.label}
      </a>
    </p>
  );
}

export const SECTION_TITLE = "font-semibold text-[21px] leading-[1.2] tracking-[-0.015em] lg:text-[23px]";

/** How many a group holds, beside its name. */
export function Count({ of }: { of: number }) {
  return <span className="ml-2.5 font-normal text-[15px] text-muted-foreground tracking-normal">{of}</span>;
}

/** One kind of a list, such as the Blocks with a screen. */
export function Group({ title, id, count, children }: { title: string; id?: string; count?: number; children: ReactNode }) {
  return (
    <section className="mt-[38px] scroll-mt-6 lg:mt-[54px]" id={id}>
      <h2 className={SECTION_TITLE}>
        {title}
        {count === undefined ? null : <Count of={count} />}
      </h2>
      <div className="mt-3 lg:mt-4">{children}</div>
    </section>
  );
}

/** Items with a picture at the side: one card with a row for each on a phone, a card each past it. */
export const SIDE_LIST =
  "max-sm:relative max-sm:overflow-hidden max-sm:rounded-[20px] max-sm:bg-card max-sm:after:pointer-events-none max-sm:after:absolute max-sm:after:inset-0 max-sm:after:rounded-[inherit] max-sm:after:shadow-[inset_0_0_0_1px_var(--border)] max-sm:[&>*+*]:border-t sm:grid sm:grid-cols-2 sm:gap-3 lg:grid-cols-3 lg:gap-3.5";

export const SIDE_ROW = cn(
  "flex h-full min-w-0 items-center gap-3.5 py-[9px] pr-[18px] pl-3 max-sm:hover:bg-foreground/3 sm:rounded-[20px] sm:bg-card sm:shadow-[inset_0_0_0_1px_var(--border)] sm:hover:shadow-[inset_0_0_0_1.5px_var(--muted-foreground)] lg:gap-4 lg:rounded-[22px] lg:py-3 lg:pr-5 lg:pl-3.5",
  FOCUS,
  "max-sm:-outline-offset-4 max-sm:rounded-[20px]",
);

/** An item's picture in a list, three quarters as high as it is wide. Its box keeps its place when the build has no picture. */
export function ItemPicture({ src, className, lazy = false }: { src: string | null; className: string; lazy?: boolean }) {
  if (src === null) return <span className={cn("block", className)} />;
  return (
    <img
      alt=""
      className={cn("block object-contain", className)}
      data-testid="item-picture"
      decoding="async"
      height={360}
      loading={lazy ? "lazy" : undefined}
      src={src}
      width={480}
    />
  );
}

/** An item's name, with a line of facts under it. */
export function ItemWords({ name, facts, className }: { name: string; facts: ReactNode; className?: string }) {
  return (
    <span className={cn("block min-w-0", className)}>
      <span className="wrap-anywhere block font-semibold text-base leading-[1.3] tracking-[-0.01em] lg:text-[17px]">{name}</span>
      {facts === "" ? null : <span className="mt-[3px] block text-[14.5px] text-muted-foreground leading-[1.4] lg:text-[15px]" data-testid="facts">{facts}</span>}
    </span>
  );
}

const PILL = cn("cursor-pointer rounded-full px-5 pt-[9px] pb-2.5 font-semibold text-base max-sm:px-[15px] max-sm:text-[15px]", FOCUS);

export const PILL_LINE = cn(PILL, "shadow-[inset_0_0_0_1.5px_currentColor] hover:bg-foreground/6");

/** The text with each "Wi-Fi" kept on one line, which a browser would break at its hyphen. */
function unbroken(text: string): ReactNode[] {
  return text.split(/(Wi-Fi)/).map((piece, at) =>
    piece === "Wi-Fi" ? (
      <span className="whitespace-nowrap" key={at}>
        {piece}
      </span>
    ) : (
      piece
    ),
  );
}

/** What a search says when the list has nothing for it, and where to go on. */
export function Answer({ title, text, action, children }: { title: string; text: string; action: ReactNode; children?: ReactNode }) {
  return (
    <div className={cn(CARD, "max-w-[760px] px-[22px] pt-[26px] pb-6 lg:rounded-[24px] lg:px-9 lg:pt-[34px] lg:pb-8")}>
      <h2 className="wrap-anywhere font-semibold text-[23px] leading-[1.2] tracking-[-0.02em] lg:text-[26px]">{unbroken(title)}</h2>
      <p className="wrap-anywhere mt-2 text-muted-foreground">{unbroken(text)}</p>
      {children}
      <div className="mt-5 flex flex-wrap gap-2.5">
        <a className={cn(PILL, "bg-foreground text-background hover:opacity-85")} href="/#start">
          Start a project
        </a>
        {action}
      </div>
    </div>
  );
}

/** A row of choices in a round frame. Each is a button with `aria-pressed`, or a link, where the page
 * that is open has `aria-current`. */
export const SWITCH = "inline-flex rounded-full bg-secondary p-1 font-semibold";

export const SWITCH_CHOICE = cn(
  "cursor-pointer whitespace-nowrap rounded-full text-muted-foreground hover:text-foreground",
  "aria-pressed:bg-[light-dark(#ffffff,#454a57)] aria-pressed:text-foreground aria-pressed:shadow-[0_1px_4px_rgba(20,22,30,0.14)]",
  "aria-[current=page]:bg-[light-dark(#ffffff,#454a57)] aria-[current=page]:text-foreground aria-[current=page]:shadow-[0_1px_4px_rgba(20,22,30,0.14)]",
  FOCUS,
);

export function Section({ title, id, children }: { title: string; id?: string; children: ReactNode }) {
  return (
    <section className="mt-12 min-w-0 scroll-mt-6 lg:mt-[60px]" id={id}>
      <h2 className={SECTION_TITLE}>{title}</h2>
      <div className="mt-3.5">{children}</div>
    </section>
  );
}

function Chevron() {
  return (
    <svg
      aria-hidden="true"
      className="size-[18px] flex-none text-muted-foreground transition-transform duration-150 group-open/fold:rotate-180"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth="2"
      viewBox="0 0 24 24"
    >
      <path d="m6 9 6 6 6-6" />
    </svg>
  );
}

/** A row that opens. `side` is a few words at its far end, on a wide screen. */
export function Fold({
  title,
  side,
  children,
  flush = false,
  className,
  ...props
}: Omit<ComponentProps<"details">, "title"> & { title: ReactNode; side?: ReactNode; flush?: boolean }) {
  return (
    <details className={cn("group/fold", className)} {...props}>
      <summary
        className={cn(
          "flex cursor-pointer list-none items-center gap-3 px-5 py-3.5 font-[550] hover:bg-foreground/3 [&::-webkit-details-marker]:hidden",
          FOCUS,
          "-outline-offset-4 rounded-[20px]",
        )}
      >
        <span className="mr-auto min-w-0">{title}</span>
        {side === undefined ? null : (
          <span className="min-w-0 text-right font-normal text-[15px] text-muted-foreground max-sm:hidden">{side}</span>
        )}
        <Chevron />
      </summary>
      <div className={flush ? "border-t" : "px-5 pb-[18px] text-muted-foreground"}>{children}</div>
    </details>
  );
}

/** Stands where install lines show in a build with `__ORBE_SITE_INSTALL__`, so a page never shows a
 * command that fails. */
export function CliComing() {
  return (
    <p className="max-w-[760px] text-muted-foreground" data-testid="cli-coming">
      The orbe CLI is coming. Its source and binaries are not public yet, so there is nothing to install today. Until then, browse the parts and play
      the Blocks here.
    </p>
  );
}

/** A command on orbe's dark ground, with a Copy button. Each page shows install lines only under
 * `__ORBE_SITE_INSTALL__`, so a build without the flag holds none of them. `stacked` puts the button
 * over a phone's right corner, so an address in the command has the whole width. */
export function Command({ text, testId, stacked = false }: { text: string; testId?: string; stacked?: boolean }) {
  return (
    <div
      className={cn(
        "relative flex min-w-0 max-w-[760px] items-start gap-3 rounded-2xl bg-screen py-2 pr-2 pl-[19px] text-screen-foreground shadow-[0_0_0_1px_var(--border)]",
        stacked && "max-sm:pr-3",
      )}
      data-copy-root
      data-testid={testId}
    >
      <pre
        className={cn(
          "wrap-anywhere min-w-0 flex-1 whitespace-pre-wrap py-[7px] font-medium font-mono text-sm leading-[1.65]",
          stacked && "max-sm:pt-3.5",
        )}
        data-copy-text
      >
        {text}
      </pre>
      <CopyButton className={stacked ? "max-sm:absolute max-sm:top-2 max-sm:right-2" : undefined} text={text} />
    </div>
  );
}

/** The line that installs orbe, or adds a part or a Block. */
export function Install({ line }: { line: string }) {
  return <Command testId="install" text={line} />;
}

/** A table with a header row, its cells given as rows, in a card unless it is in one. */
export function Table({
  head,
  rows,
  bare = false,
}: {
  head: readonly string[];
  rows: readonly (readonly ReactNode[])[];
  bare?: boolean;
}) {
  return (
    <div className={cn(!bare && CARD, "overflow-x-auto")}>
      <table className="w-full border-collapse text-left text-base">
        <thead>
          <tr className="text-[14.5px] text-muted-foreground">
            {head.map((cell) => (
              <th className="px-5 pt-[11px] pb-2.5 font-[550] max-[359px]:px-3.5" key={cell}>
                {cell}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, index) => (
            <tr className="border-t align-top" key={index}>
              {row.map((cell, column) => (
                <td className="px-5 py-[11px] max-[359px]:px-3.5" key={column}>
                  {cell}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
