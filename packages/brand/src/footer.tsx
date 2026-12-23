import { cn, COLUMN, FOCUS } from "./classes";
import type { SiteLink } from "./header";
import { Wordmark } from "./mark";

/** The end of every page: the license, and a list of links under each name. */
export function Footer({ lists }: { lists: readonly { name: string; links: readonly SiteLink[] }[] }) {
  return (
    <footer
      className={cn(
        COLUMN,
        "flex flex-wrap gap-x-[60px] gap-y-7 pt-2.5 pb-10 text-[15.5px] text-muted-foreground lg:gap-x-[90px] lg:pb-[52px]",
      )}
    >
      <div className="max-lg:basis-full lg:flex-1">
        <Wordmark className="-ml-1 text-[26px]" />
        <p className="mt-3">
          © 2026 Orbefab
          <br />
          Open source under MIT or Apache-2.0.
        </p>
      </div>
      {lists.map(({ links, name }) => (
        <div key={name}>
          <b className="text-foreground">{name}</b>
          <ul className="mt-1.5 grid gap-1.5">
            {links.map(({ href, label }) => (
              <li key={label}>
                <a className={cn("hover:text-foreground", FOCUS)} href={href}>
                  {label}
                </a>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </footer>
  );
}
