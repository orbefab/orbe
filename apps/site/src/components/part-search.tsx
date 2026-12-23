import { cn } from "@orbe/brand/classes";
import { useEffect, useState } from "react";
import type { Listed } from "../data";
import { CARD_LINK } from "../pages/layout";
import { search } from "../search";
import { groupParts } from "../sections";

function PartGrid({ parts }: { parts: readonly Listed[] }) {
  return (
    <ul className="mt-4 grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
      {parts.map((part) => (
        <li data-part={part.name} key={part.name}>
          <a className={cn(CARD_LINK, "flex h-full min-w-0 flex-col")} href={part.href}>
            {part.picture === null ? null : (
              <img
                alt=""
                className="block aspect-[4/3] w-full object-contain px-4 pt-4 max-sm:aspect-auto max-sm:h-40"
                data-testid="part-picture"
                decoding="async"
                height={360}
                loading="lazy"
                src={part.picture}
                width={480}
              />
            )}
            <span className="flex min-w-0 flex-1 flex-col gap-1 p-4 max-sm:flex-row max-sm:items-center max-sm:justify-between max-sm:gap-3">
              <span className="min-w-0 font-medium">{part.title}</span>
              {part.use === "" ? null : <span className="text-[15px] text-muted-foreground sm:mt-auto">{part.use}</span>}
            </span>
          </a>
        </li>
      ))}
    </ul>
  );
}

/** Every part grouped into sections, and a box that finds parts across all sections as
 * `orbe search` does. */
export function PartSearch({ parts }: { parts: readonly Listed[] }) {
  const [query, setQuery] = useState("");
  useEffect(() => setQuery(new URLSearchParams(window.location.search).get("q") ?? ""), []);
  const searching = query.trim() !== "";
  const shown = searching ? search(parts, query) : parts;
  const groups = searching ? [] : groupParts(parts);
  const change = (text: string) => {
    setQuery(text);
    const url = new URL(window.location.href);
    if (text.trim() === "") url.searchParams.delete("q");
    else url.searchParams.set("q", text);
    window.history.replaceState(null, "", url);
  };
  return (
    <div>
      <label className="block">
        <span className="font-semibold">Search</span>
        <input
          className="mt-2 w-full rounded-full bg-card px-6 py-3.5 shadow-[inset_0_0_0_1px_var(--border)] outline-none focus:shadow-[inset_0_0_0_2px_var(--brand)]"
          name="q"
          onChange={(event) => change(event.target.value)}
          placeholder="led, 0603, kingbright, board"
          type="search"
          value={query}
        />
      </label>
      <p className="mt-3 text-[15px] text-muted-foreground" data-testid="count">
        {shown.length === parts.length ? `${parts.length} parts` : `${shown.length} of ${parts.length} parts`}
      </p>
      {searching ? (
        <PartGrid parts={shown} />
      ) : (
        <div>
          {groups.map((group) => (
            <section className="mt-10 first:mt-6" data-section={group.section} key={group.section}>
              <div className="flex items-baseline justify-between gap-4 border-border border-b pb-2">
                <h2 className="font-semibold">{group.section}</h2>
                <span className="text-[15px] text-muted-foreground">{group.parts.length}</span>
              </div>
              <PartGrid parts={group.parts} />
            </section>
          ))}
        </div>
      )}
    </div>
  );
}
