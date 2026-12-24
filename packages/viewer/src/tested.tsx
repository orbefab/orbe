// What the last `orbe test` run says of the project: the word beside its name, and the card a
// press on it opens. The session judges, and this only shows its message.

import { Check, Minus, X } from "lucide-react";
import type { ReactNode } from "react";
import type { Ref, SceneMessage, TestedMessage, TestedTest } from "./protocol";
import { instanceAt } from "./refs";

/** The word beside the project's name, a button that opens the card. It is as quiet as the rest of
 * the page's small text, and red only when something is wrong. It is as tall as the bar's chips,
 * and gives back what of that its line does not need. */
export function TestedWord({ tested, open, onPress }: { tested: TestedMessage; open: boolean; onPress: () => void }) {
  const look = tested.state === "failed" ? "font-semibold text-orbe-bad hover:underline" : "text-orbe-muted hover:text-orbe-fg";
  return (
    <button
      aria-expanded={open}
      className={`pointer-events-auto -my-1.5 flex min-h-9 min-w-9 max-w-full items-center gap-1 rounded-full px-1 font-orbe text-sm [text-shadow:0_0_6px_var(--screen)] ${look}`}
      data-state={tested.state}
      data-testid="tested"
      onClick={onPress}
      type="button"
    >
      <span className="sr-only">Last test: </span>
      {tested.state === "tested" ? <Check aria-hidden="true" className="size-3.5 shrink-0" /> : null}
      <span className="truncate">{tested.label}</span>
    </button>
  );
}

/** Tells a screen reader each change of the result. */
export function TestedStatus({ tested }: { tested: TestedMessage | null }) {
  return (
    <span className="sr-only" data-testid="test-status" role="status">
      {tested === null ? "" : `Last test: ${tested.label}`}
    </span>
  );
}

/** `text` with what stands between backticks set as code. */
function Said({ text }: { text: string }) {
  return text.split(/`([^`]+)`/).map((piece, k) =>
    k % 2 === 0 ? (
      piece
    ) : (
      <code className="rounded-md bg-orbe-field box-decoration-clone px-1 font-orbe-mono text-[0.9em] wrap-anywhere" key={k}>
        {piece}
      </code>
    ),
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-1.5">
      <h3 className="m-0 text-xs font-semibold text-orbe-muted">{title}</h3>
      {children}
    </section>
  );
}

/** One test: its file, what it checks, and why it did not pass. */
function Test({ test }: { test: TestedTest }) {
  const bad = test.outcome === "failed" || test.outcome === "problem";
  const Icon = test.outcome === "passed" ? Check : bad ? X : Minus;
  return (
    <li className="flex gap-2" data-outcome={test.outcome} data-testid="test-row">
      <Icon aria-hidden="true" className={`mt-0.5 size-4 shrink-0 ${bad ? "text-orbe-bad" : "text-orbe-muted"}`} />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5 wrap-anywhere">
        <span className="font-semibold" title={test.file}>
          <span className="sr-only">{bad ? "Failed: " : test.outcome === "passed" ? "Passed: " : ""}</span>
          {test.file.replace(/^tests\//, "")}
        </span>
        {test.about === undefined ? null : <span className="line-clamp-2 text-xs text-orbe-muted">{test.about}</span>}
        {test.outcome === "not_run" ? <span className="text-xs text-orbe-muted">Not run this time</span> : null}
        {test.why === undefined ? null : (
          <span>
            <Said text={test.why} />
          </span>
        )}
      </div>
    </li>
  );
}

/** The card: each test and how it ended, what no test read, and what else the verdict lists. A
 * press on a part's name points at the part, and a second press lets it go. */
export function TestBody({ tested, scene, pointed, point }: { tested: TestedMessage; scene: SceneMessage; pointed: Ref | null; point: (ref: Ref | null) => void }) {
  const { tests = [], never_checked = [], lists = [], at_s } = tested;
  const part = (name: string) => {
    const path = (name.split(" ")[0] ?? name).split(".");
    // A name with no part in this scene is only text.
    if (instanceAt(scene, path) === undefined) return <span className="py-1 font-semibold wrap-anywhere">{name}</span>;
    const ref: Ref = `@${path.join(".")}`;
    return (
      <button
        aria-label={`Point at ${name}`}
        aria-pressed={pointed === ref}
        className="min-h-8 max-w-full rounded-2xl bg-orbe-field px-3 py-1 text-left text-sm font-semibold wrap-anywhere hover:bg-orbe-lift aria-pressed:bg-orbe-fg aria-pressed:text-orbe-ground pointer-coarse:min-h-10"
        data-testid="test-part"
        onClick={() => point(pointed === ref ? null : ref)}
        type="button"
      >
        {name}
      </button>
    );
  };
  return (
    <div className="flex flex-col gap-3.5 px-3.5 pb-3.5 pt-0.5 text-sm leading-snug" data-testid="test-card">
      {[tested.why, tested.next].map((text) =>
        text === undefined ? null : (
          <p className="m-0 wrap-anywhere" key={text}>
            <Said text={text} />
          </p>
        ),
      )}
      {tests.length === 0 ? null : (
        <ul aria-label="Tests" className="m-0 flex list-none flex-col gap-2.5 p-0">
          {tests.map((test) => (
            <Test key={test.file} test={test} />
          ))}
        </ul>
      )}
      {never_checked.length === 0 ? null : (
        <Section title="Never checked">
          <div className="flex flex-wrap gap-1.5">
            {never_checked.map((name) => (
              <div className="min-w-0 max-w-full" key={name}>
                {part(name)}
              </div>
            ))}
          </div>
          <p className="m-0 text-xs text-orbe-muted">No test read these. Ask your agent to test them.</p>
        </Section>
      )}
      {lists.map(({ title, lines }) => (
        <Section key={title} title={title}>
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
            {lines.map((line) => (
              <li className="rounded-orbe bg-orbe-field px-3 py-2 wrap-anywhere" key={line}>
                {line}
              </li>
            ))}
          </ul>
        </Section>
      ))}
      {at_s === undefined ? null : <p className="m-0 text-xs text-orbe-muted">Tested {new Date(at_s * 1000).toLocaleString()}</p>}
    </div>
  );
}
