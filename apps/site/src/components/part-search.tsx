import { cn, FOCUS } from "@orbe/brand/classes";
import { useEffect, useState } from "react";
import type { BlockCard, Listed } from "../data";
import { BlockList } from "../pages/blocks";
import { CARD, CARD_LINK, Count, Fold, Group, ItemPicture, ItemWords, ROWS, SECTION_TITLE } from "../pages/layout";
import { answer } from "../search";
import { groupParts, SMALL_PARTS } from "../sections";

/** Parts with their pictures at the side in one card on a phone, and a card each past it. */
function PartGrid({ parts }: { parts: readonly Listed[] }) {
  return (
    <ul
      className={cn(
        "max-sm:relative max-sm:overflow-hidden max-sm:rounded-[20px] max-sm:bg-card max-sm:after:pointer-events-none max-sm:after:absolute max-sm:after:inset-0 max-sm:after:rounded-[inherit] max-sm:after:shadow-[inset_0_0_0_1px_var(--border)] max-sm:[&>*+*]:border-t",
        "sm:grid sm:grid-cols-3 sm:gap-3 lg:grid-cols-4 lg:gap-4",
      )}
    >
      {parts.map((part) => (
        <li data-part={part.name} key={part.name}>
          <a
            className={cn(
              CARD_LINK,
              "flex h-full min-w-0 max-sm:items-center max-sm:gap-3.5 max-sm:bg-transparent max-sm:py-[9px] max-sm:pr-[18px] max-sm:pl-3 max-sm:shadow-none max-sm:-outline-offset-4 max-sm:hover:bg-foreground/3 max-sm:hover:shadow-none sm:flex-col",
            )}
            href={part.href}
          >
            <ItemPicture className="max-sm:h-[54px] max-sm:w-[72px] max-sm:flex-none sm:aspect-[4/3] sm:w-full sm:px-4 sm:pt-4" lazy src={part.picture} />
            <ItemWords className="sm:px-[18px] sm:pt-2 sm:pb-[17px]" facts={part.use} name={part.title} />
          </a>
        </li>
      ))}
    </ul>
  );
}

const PILL = cn("cursor-pointer rounded-full px-5 pt-[9px] pb-2.5 font-semibold text-base", FOCUS);

/** What the page says when orbe has no such part: the Blocks that match, and where to go on. */
function NoPart({ query, blocks, reset }: { query: string; blocks: readonly BlockCard[]; reset: () => void }) {
  return (
    <div className="mt-6 lg:mt-8" data-testid="no-part">
      <div className={cn(CARD, "max-w-[760px] px-[22px] pt-[26px] pb-6 lg:rounded-[24px] lg:px-9 lg:pt-[34px] lg:pb-8")}>
        <h2 className="font-semibold text-[23px] leading-[1.2] tracking-[-0.02em] lg:text-[26px]">orbe does not have this part yet</h2>
        <p className="wrap-anywhere mt-2 text-muted-foreground">
          {blocks.length === 0
            ? "Tell your agent what you want to build. It can start from the parts orbe has."
            : `${blocks.length === 1 ? "A Block matches" : `${blocks.length} Blocks match`} “${query.trim()}”.`}
        </p>
        <div className="mt-5 flex flex-wrap gap-2.5">
          <a className={cn(PILL, "bg-foreground text-background hover:opacity-85")} href="/#start">
            Start a project
          </a>
          <button className={cn(PILL, "shadow-[inset_0_0_0_1.5px_currentColor] hover:bg-foreground/6")} onClick={reset} type="button">
            See all parts
          </button>
        </div>
      </div>
      {blocks.length === 0 ? null : (
        <Group title="Blocks">
          <BlockList blocks={blocks} />
        </Group>
      )}
    </div>
  );
}

/** Every part in its group, and a box that finds parts across all groups as `orbe search` does. A
 * search with no part finds the group or the Blocks of that name. */
export function PartSearch({ parts, blocks }: { parts: readonly Listed[]; blocks: readonly BlockCard[] }) {
  const [query, setQuery] = useState("");
  useEffect(() => setQuery(new URLSearchParams(window.location.search).get("q") ?? ""), []);
  const searching = query.trim() !== "";
  const found = searching ? answer(parts, blocks, query) : undefined;
  const change = (text: string) => {
    setQuery(text);
    const url = new URL(window.location.href);
    if (text.trim() === "") url.searchParams.delete("q");
    else url.searchParams.set("q", text);
    window.history.replaceState(null, "", url);
  };
  return (
    <div>
      <label className="relative mt-5 block lg:mt-7" data-js>
        <span className="sr-only">Search the parts</span>
        <svg
          aria-hidden="true"
          className="absolute top-1/2 left-5 size-5 -translate-y-1/2 text-muted-foreground"
          fill="none"
          stroke="currentColor"
          strokeLinecap="round"
          strokeLinejoin="round"
          strokeWidth="2"
          viewBox="0 0 24 24"
        >
          <circle cx="11" cy="11" r="8" />
          <path d="m21 21-4.3-4.3" />
        </svg>
        <input
          autoComplete="off"
          className="h-[54px] w-full rounded-full bg-card pr-[22px] pb-0.5 pl-[52px] text-[17px] shadow-[inset_0_0_0_1px_var(--border)] outline-none placeholder:text-muted-foreground focus:shadow-[inset_0_0_0_2px_var(--brand)] [&::-webkit-search-cancel-button]:appearance-none"
          name="q"
          onChange={(event) => change(event.target.value)}
          placeholder="led, button, temperature"
          type="search"
          value={query}
        />
      </label>
      <p className="mt-3 pl-5 text-[15px] text-muted-foreground" data-testid="count" role="status">
        {found === undefined ? `${parts.length} parts` : `${found.parts.length} of ${parts.length} parts`}
      </p>
      {found === undefined ? (
        groupParts(parts).map(({ section, parts: its }) =>
          section === SMALL_PARTS ? (
            <div className={cn(ROWS, "mt-[38px] lg:mt-[54px]")} data-section={section} key={section}>
              <Fold
                side="Resistors, chips, headers and cables"
                title={
                  <h2 className={cn(SECTION_TITLE, "inline")}>
                    {section}
                    <Count of={its.length} />
                  </h2>
                }
              >
                <PartGrid parts={its} />
              </Fold>
            </div>
          ) : (
            <div data-section={section} key={section}>
              <Group count={its.length} title={section}>
                <PartGrid parts={its} />
              </Group>
            </div>
          ),
        )
      ) : found.parts.length > 0 ? (
        <div className="mt-6">
          <PartGrid parts={found.parts} />
        </div>
      ) : (
        <NoPart blocks={found.blocks} query={query} reset={() => change("")} />
      )}
    </div>
  );
}
