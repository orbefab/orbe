import { type ClassValue, clsx } from "clsx";
import { twMerge } from "tailwind-merge";

/** Joins classes. Of two that set the same thing, the last wins. */
export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

/** The page's column, 1184 wide inside its margins. */
export const COLUMN = "mx-auto w-full max-w-[1280px] px-5 lg:px-12";

/** The ring around what has the keyboard's focus. */
export const FOCUS = "outline-offset-3 focus-visible:outline-3 focus-visible:outline-foreground";
