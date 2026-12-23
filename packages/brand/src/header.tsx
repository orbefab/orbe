import { cn, COLUMN, FOCUS } from "./classes";
import { Wordmark } from "./mark";
import { ThemeSwitch } from "./theme";

export interface SiteLink {
  label: string;
  href: string;
}

/**
 * The top of every page: the wordmark, the menu and the button for light and dark. On a phone the menu
 * is a row of its own. Links load a whole page, since they cross from one site to the other. `current`
 * is the href of the menu's page that is open.
 */
export function Header({
  className,
  current,
  github,
  home,
  links,
}: {
  className?: string;
  current?: string;
  github: string;
  home: string;
  links: readonly SiteLink[];
}) {
  return (
    <header
      className={cn(COLUMN, "flex flex-wrap items-center gap-x-2.5 py-5 font-medium text-base lg:py-6", className)}
    >
      <a className={cn("mr-auto", FOCUS)} href={home}>
        <Wordmark className="-ml-1 text-[26px]" />
      </a>
      <nav
        aria-label="Main"
        className="flex items-center gap-[30px] max-sm:order-1 max-sm:mt-1.5 max-sm:basis-full max-sm:gap-[26px]"
      >
        {links.map(({ href, label }) => (
          <a
            aria-current={href === current ? "page" : undefined}
            className={cn(
              "relative py-2 after:absolute after:inset-x-0 after:bottom-[3px] after:h-[2.5px] after:rounded-full hover:opacity-70 aria-[current]:after:bg-brand max-sm:py-2.5 max-sm:after:bottom-[5px]",
              FOCUS,
            )}
            href={href}
            key={label}
          >
            {label}
          </a>
        ))}
        <a
          className={cn(
            "py-2 max-sm:py-2.5 max-sm:hover:opacity-70 sm:rounded-full sm:px-[18px] sm:shadow-[inset_0_0_0_1.5px_currentColor] sm:hover:bg-foreground/8",
            FOCUS,
          )}
          href={github}
        >
          GitHub
        </a>
      </nav>
      <ThemeSwitch />
    </header>
  );
}
