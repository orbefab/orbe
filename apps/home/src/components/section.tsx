import { cn } from "@orbe/brand/classes";
import type { ComponentProps } from "react";

export function Title({ className, ...props }: ComponentProps<"h2">) {
  return (
    <h2
      className={cn(
        "font-semibold text-[29px] leading-[1.08] tracking-[-0.025em] lg:text-[36px]",
        className,
      )}
      {...props}
    />
  );
}

export function Lead({ className, ...props }: ComponentProps<"p">) {
  return (
    <p className={cn("mt-2.5 text-[17px] text-muted-foreground lg:text-lg", className)} {...props} />
  );
}

/** Keeps ESP32-S3 on one line, which its hyphen would let break. */
export function Words({ children }: { children: string }) {
  return children.split(/(ESP32-S3)/).map((part, index) =>
    index % 2 ? (
      <span className="whitespace-nowrap" key={index}>
        {part}
      </span>
    ) : (
      part
    ),
  );
}
