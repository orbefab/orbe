import { Fragment, useRef, useState } from "react";

/** Why the session closed, and how to open its scene again: `reopen`, the command for it. */
export function ClosedCard({ reason, reopen }: { reason: string; reopen: string }) {
  const [copied, setCopied] = useState(false);
  const command = useRef<HTMLElement>(null);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(reopen);
      setCopied(true);
    } catch {
      if (command.current !== null) window.getSelection()?.selectAllChildren(command.current);
    }
  };
  return (
    <div className="grid w-full max-w-[21rem] gap-2.5 rounded-orbe-card bg-orbe-panel p-5 text-left text-sm leading-normal shadow-orbe" role="alert">
      <h2 className="text-base font-semibold">The simulation closed</h2>
      <p className="text-orbe-muted">
        {/* A reason names a command as the CLI does, between two backticks. */}
        {reason.split("`").map((text, k) => (k % 2 === 1 ? <code className="font-orbe-mono text-orbe-fg" key={text}>{text}</code> : text))} Your project is saved.
      </p>
      <p className="text-orbe-muted">To open it again, ask your agent, or run this in the project's folder:</p>
      <div className="flex items-center justify-between gap-3 rounded-orbe bg-orbe-ground p-2 pl-3">
        <code className="min-w-0 font-orbe-mono text-[13px] [overflow-wrap:anywhere]" ref={command}>
          {/* A line breaks between two words, not inside `--headed`. */}
          {reopen.split(" ").map((word, k) => (
            <Fragment key={`${k} ${word}`}>
              {k === 0 ? null : " "}
              <span className="inline-block max-w-full">{word}</span>
            </Fragment>
          ))}
        </code>
        <button className="min-h-8 shrink-0 rounded-full bg-orbe-fg px-3.5 text-xs font-semibold text-orbe-ground" onClick={() => void copy()} type="button">
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
    </div>
  );
}
