import { cn, FOCUS } from "@orbe/brand/classes";
import { MENU } from "@orbe/brand/links";
import { PageTitle } from "./layout";

/** The same words as the home page's own. */
export function NotFoundPage() {
  return (
    <div className="py-[60px] lg:py-[90px]">
      <PageTitle className="text-[42px] leading-[1.02] tracking-[-0.04em] sm:text-[52px] lg:text-[64px]">Page not found</PageTitle>
      <p className="mt-4 text-muted-foreground text-lg">Try one of these.</p>
      <div className="mt-6 flex flex-wrap gap-3">
        {MENU.map(({ href, label }) => (
          <a
            className={cn("rounded-full px-6 py-3.5 font-semibold leading-normal shadow-[inset_0_0_0_1.5px_currentColor] hover:bg-foreground/8", FOCUS)}
            href={href}
            key={label}
          >
            {label}
          </a>
        ))}
      </div>
    </div>
  );
}
