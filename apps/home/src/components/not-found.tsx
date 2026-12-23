import { cn, COLUMN } from "@orbe/brand/classes";
import { MENU } from "@orbe/brand/links";
import { PillLink } from "./controls";

export function NotFound() {
  return (
    <div className={cn(COLUMN, "pt-[150px] pb-[92px] lg:pt-[190px] lg:pb-[150px]")}>
      <h1 className="font-[650] text-[42px] leading-[1.02] tracking-[-0.04em] sm:text-[52px] lg:text-[64px]">
        Page not found
      </h1>
      <p className="mt-4 text-muted-foreground">Try one of these.</p>
      <div className="mt-6 flex flex-wrap gap-3">
        {MENU.map(({ href, label }) => (
          <PillLink href={href} key={label} look="line">
            {label}
          </PillLink>
        ))}
      </div>
    </div>
  );
}
