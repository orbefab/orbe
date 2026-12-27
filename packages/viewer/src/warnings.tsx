// The warnings nothing accepted, at the top of the view: a short list the first one opens, and a
// small mark in the corner once a person closes it. The box around the part is viewer.tsx's.

import { X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { Figures } from "./figures";
import { useLatest } from "./hooks";
import { PANEL } from "./play-bar";
import { ReadRounds } from "./read-rounds";
import type { SessionSource } from "./session";

/** How often the open list reads its warnings again while the session plays, in ms of wall time. */
const READ_MS = 1000;
/** The most of the view's height the list takes, and the least it needs for one warning, in CSS px. */
const SHARE = 0.3;
const LEAST_PX = 88;

/** What a rating's warning says up to its limit, and what may follow the limit. */
const RATING = /^(.*(?:over its|beyond the|outside its|above its|below its|below the) [^;]*?)(?: for [\d.]+ ?[a-zµ]+)?(?:;.*)?$/;

/** `message` as one short sentence: which part, what it reads and the limit that breaks. How it was
 * averaged, for how long and what to do about it stay in the message. Anything but a rating is whole. */
export function shortWarning(message: string): string {
  const said = RATING.exec(message)?.[1];
  if (said === undefined) return message;
  const short = said
    .replace(/ with an? \S+ ?[a-zµ]* time constant/, "")
    .replace(/ while it is [^,]+/, "")
    // The unit says which reading of a part it is.
    .replace(/^(\S+)\.(?:i(?=[^,]* m?A\b)|p(?=[^,]* m?W\b)|v(?=[^,]* m?V\b))/, "$1");
  const amps = [...short.matchAll(/(\d\S*) A\b/g)].map(([, value]) => Number(value));
  return amps.every((value) => value < 1) ? short.replace(/(\d\S*) A\b/g, (_, value: string) => `${Number((Number(value) * 1000).toPrecision(6))} mA`) : short;
}

/** The messages of the warnings nothing accepted, read again as the session goes on, from `first`. */
function useWarnings(source: SessionSource, first: string): readonly string[] {
  const [list, setList] = useState<readonly string[]>([first]);
  useEffect(() => {
    type Found = { readonly message?: string; readonly severity?: string; readonly accepted?: unknown; readonly data?: { readonly now?: unknown } };
    const read = () =>
      source.send({ cmd: "snapshot" }).then(
        (reply) => {
          const found = reply.ok ? ((reply.data as { diagnostics?: Found[] } | undefined)?.diagnostics ?? []) : [];
          // A reading over its rating for now is not a warning yet, and the fault has its own note.
          return { ok: true, kind: "warnings", value: found.filter((each) => each.accepted == null && each.data?.now !== true && each.severity !== "error").map((each) => each.message ?? "") } as const;
        },
        () => ({ ok: false, message: "", hint: "" }) as const,
      );
    return new ReadRounds(
      source,
      ["@"],
      READ_MS,
      read,
      (got) => {
        const reply = got.get("@");
        if (reply?.ok === true && (reply.value as string[]).length > 0) setList(reply.value as string[]);
      },
      () => {},
    ).start();
  }, [source]);
  return list;
}

const Mark = () => (
  <span aria-hidden="true" className="grid size-[1.125rem] shrink-0 place-items-center rounded-full bg-orbe-warn text-xs font-bold leading-none text-black">
    !
  </span>
);

function List({ source, first, height, close }: { source: SessionSource; first: string; height: number; close: () => void }) {
  const list = useWarnings(source, first);
  /** The line that shows its whole message. */
  const [whole, setWhole] = useState<number | null>(null);
  return (
    <section aria-label="Warnings" className={`${PANEL} flex w-104 max-w-full flex-col rounded-orbe-card text-sm`} data-corner data-testid="warnings" style={{ maxHeight: Math.max(LEAST_PX, height * SHARE) }}>
      <header className="flex shrink-0 items-center py-0.5 pl-3.5 pr-1">
        <h2 className="m-0 flex-1 text-sm font-semibold">Warnings</h2>
        <button aria-label="Close Warnings" className="grid size-9 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg" onClick={close} type="button">
          <X aria-hidden="true" className="size-4" />
        </button>
      </header>
      <ul className="m-0 min-h-0 list-none overflow-y-auto overscroll-contain px-1.5 pb-1.5">
        {list.map((message, k) => (
          <li key={k}>
            <button
              aria-expanded={whole === k}
              className="flex min-h-9 w-full items-start gap-2 rounded-orbe px-2 py-2 text-left leading-snug hover:bg-orbe-field"
              data-testid="warning"
              onClick={() => setWhole(whole === k ? null : k)}
              type="button"
            >
              <Mark />
              <span className={`min-w-0 wrap-anywhere ${whole === k ? "" : "line-clamp-3"}`}>
                <Figures>{whole === k ? message : shortWarning(message)}</Figures>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** A line across the view with `children` at its start and the mark at its end, so the mark covers
 * none of them, and the list under it. */
export function Warnings({ source, small, setSmall, height, children }: { source: SessionSource; small: boolean; setSmall: (small: boolean) => void; /** The view's height, in CSS px. */ height: number; children: ReactNode }) {
  const warning = useLatest(source)?.warning;
  return (
    <>
      <div className="flex w-full items-start gap-2 empty:hidden">
        {children}
        {warning === undefined || !small ? null : (
          <button
            aria-label={`Show ${warning.count === 1 ? "the warning" : `the ${warning.count} warnings`}`}
            className={`${PANEL} ml-auto flex h-9 shrink-0 items-center gap-1.5 rounded-full px-2.5 text-sm font-semibold hover:bg-orbe-field`}
            data-testid="warnings-mark"
            onClick={() => setSmall(false)}
            type="button"
          >
            <Mark />
            {warning.count}
          </button>
        )}
      </div>
      {warning === undefined || small ? null : <List close={() => setSmall(true)} first={warning.message} height={height} source={source} />}
    </>
  );
}
