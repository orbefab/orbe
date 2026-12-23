import { cn, FOCUS } from "@orbe/brand/classes";
import { Pause, Play } from "lucide-react";
import type { ComponentProps } from "react";

const LOOKS = {
  solid: "bg-primary text-primary-foreground hover:opacity-85",
  line: "shadow-[inset_0_0_0_1.5px_currentColor] hover:bg-foreground/8",
};

export function PillLink({ className, look, ...props }: ComponentProps<"a"> & { look: keyof typeof LOOKS }) {
  return (
    <a
      className={cn(
        "inline-block whitespace-nowrap rounded-full px-6 py-3.5 font-semibold text-[17px] leading-normal max-lg:px-5 max-lg:py-[13px] max-lg:text-base max-[389px]:px-3.5 max-[389px]:text-[15px]",
        FOCUS,
        LOOKS[look],
        className,
      )}
      {...props}
    />
  );
}

/** Stops something that moves by itself. */
export function PauseButton({
  className,
  paused,
  what,
  ...props
}: ComponentProps<"button"> & { paused: boolean; what: string }) {
  const Icon = paused ? Play : Pause;
  return (
    <button
      aria-label={`${paused ? "Play" : "Pause"} ${what}`}
      className={cn(
        "inline-flex size-8 cursor-pointer items-center justify-center rounded-full text-muted-foreground shadow-[inset_0_0_0_1px_var(--border)] hover:text-foreground",
        FOCUS,
        className,
      )}
      data-js
      type="button"
      {...props}
    >
      <Icon aria-hidden="true" className="size-3.5 fill-current" strokeWidth={1.5} />
    </button>
  );
}

/** What orbe found: a check, or something to fix. */
export function Verdict({ ok }: { ok: boolean }) {
  return (
    <span
      aria-hidden="true"
      className={cn(
        "inline-flex size-6 flex-none items-center justify-center rounded-full font-bold text-sm text-white",
        ok ? "bg-pass" : "bg-fail",
      )}
    >
      {ok ? "✓" : "!"}
    </span>
  );
}
