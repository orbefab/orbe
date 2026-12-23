import { cn } from "@orbe/brand/classes";

/** The box over a list that finds things in it. It needs JavaScript, so without it only the list shows. */
export function SearchField({
  label,
  placeholder,
  value,
  onChange,
  className,
}: {
  label: string;
  placeholder: string;
  value: string;
  onChange: (text: string) => void;
  className?: string;
}) {
  return (
    <label className={cn("relative block", className)} data-js>
      <span className="sr-only">{label}</span>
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
        onChange={(event) => onChange(event.target.value)}
        placeholder={placeholder}
        type="search"
        value={value}
      />
    </label>
  );
}

/** Puts what a list shows in the page's address, so a link to it shows the same. An empty value leaves it. */
export function keepInAddress(values: Readonly<Record<string, string>>) {
  const url = new URL(window.location.href);
  for (const [name, value] of Object.entries(values)) {
    if (value.trim() === "") url.searchParams.delete(name);
    else url.searchParams.set(name, value);
  }
  window.history.replaceState(null, "", url);
}
