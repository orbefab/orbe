// What the last `orbe test` run says of the build: the word beside the project's name, and the
// card a press on it opens. The session judges, and this only shows its message.

import { Check, Minus, X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import type { Ref, SceneMessage, TestedFinding, TestedMessage, TestedOutcome, TestedPart, TestedTest } from "./protocol";
import { instanceAt } from "./refs";

/** The session's last word on the tests, or `reading` from a new scene until it comes. */
export type Tested = TestedMessage | "reading";

/** The word beside the project's name, a button that opens the card. It is as quiet as the rest of
 * the page's small text, and red only when a test failed or the build has a problem. It is as tall
 * as the bar's chips, and gives back what of that its line does not need. */
export function TestedWord({ tested, open, onPress }: { tested: Tested; open: boolean; onPress: () => void }) {
  const state = tested === "reading" ? undefined : tested.state;
  const look = state === "problems" ? "font-semibold text-orbe-bad hover:underline" : "text-orbe-muted hover:text-orbe-fg";
  return (
    <button
      aria-expanded={open}
      className={`pointer-events-auto -my-1.5 flex min-h-9 min-w-9 max-w-full items-center gap-1 rounded-full px-1 font-orbe text-sm [text-shadow:0_0_6px_var(--screen)] ${look}`}
      data-state={state}
      data-testid="tested"
      onClick={onPress}
      type="button"
    >
      <span className="sr-only">Last test: </span>
      {state === "clean" ? <Check aria-hidden="true" className="size-3.5 shrink-0" /> : null}
      <span className="truncate">{tested === "reading" ? "…" : tested.label}</span>
    </button>
  );
}

/** Tells a screen reader each change of the result. */
export function TestedStatus({ tested }: { tested: Tested | null }) {
  return (
    <span className="sr-only" data-testid="test-status" role="status">
      {tested === null || tested === "reading" ? "" : `Last test: ${tested.label}`}
    </span>
  );
}

const MINUTE_S = 60;
const HOUR_S = 60 * MINUTE_S;
const DAY_S = 24 * HOUR_S;

/** How long ago `at_s` was at `now_s`, both in seconds since 1970, in the largest unit that fits. */
export function ago(at_s: number, now_s: number): string {
  const past = now_s - at_s;
  const count = (each: number, unit: string) => {
    const n = Math.floor(past / each);
    return `${n} ${unit}${n === 1 ? "" : "s"} ago`;
  };
  if (past < MINUTE_S) return "just now";
  if (past < HOUR_S) return `${Math.floor(past / MINUTE_S)} min ago`;
  return past < DAY_S ? count(HOUR_S, "hour") : count(DAY_S, "day");
}

/** How often the card counts the time since the run again, in ms. */
const RECOUNT_MS = 15_000;

/** How long ago the run was, for the card's title bar. */
export function Ago({ at_s }: { at_s: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), RECOUNT_MS);
    return () => window.clearInterval(timer);
  }, [at_s]);
  return (
    <time data-testid="test-ago" dateTime={new Date(at_s * 1000).toISOString()} title={new Date(at_s * 1000).toLocaleString()}>
      {ago(at_s, now / 1000)}
    </time>
  );
}

const CODE = "font-orbe-mono text-[0.9em]";

/** `text` with what stands between backticks set as code. */
function Said({ text }: { text: string }) {
  return text.split(/`([^`]+)`/).map((piece, k) =>
    k % 2 === 0 ? (
      piece
    ) : (
      <code className={`${CODE} inline-block max-w-full rounded-md bg-orbe-field px-1 wrap-anywhere`} key={k}>
        {piece}
      </code>
    ),
  );
}

function Section({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-1.5">
      <h3 className="m-0 text-xs font-semibold text-orbe-muted">{title}</h3>
      {children}
      {hint === undefined ? null : <p className="m-0 text-xs text-orbe-muted">{hint}</p>}
    </section>
  );
}

const LIST = "m-0 flex list-none flex-col gap-1.5 p-0";

/** How each outcome reads in the list: its mark, what a screen reader hears before the test's
 * name, and what stands before the line the test ended at. */
const OUTCOMES: Readonly<Record<TestedOutcome, { icon: typeof Check; look: string; heard: string; at: string }>> = {
  passed: { icon: Check, look: "text-orbe-muted", heard: "Passed: ", at: "" },
  failed: { icon: X, look: "text-orbe-bad", heard: "Failed: ", at: "Failed at line" },
  timed_out: { icon: X, look: "text-orbe-bad", heard: "Timed out: ", at: "Timed out at line" },
  stopped: { icon: Minus, look: "text-orbe-muted", heard: "Stopped: ", at: "Stopped at what orbe cannot run, line" },
  not_run: { icon: Minus, look: "text-orbe-muted", heard: "", at: "" },
};

/** One test: its file, what it checks, and why it did not pass. */
function Test({ test, findings }: { test: TestedTest; findings: (list: readonly TestedFinding[]) => ReactNode }) {
  const { icon: Icon, look, heard, at } = OUTCOMES[test.outcome];
  const { problems = [] } = test;
  return (
    <li className="flex gap-2" data-outcome={test.outcome} data-testid="test-row">
      <Icon aria-hidden="true" className={`mt-0.5 size-4 shrink-0 ${look}`} />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5 wrap-anywhere">
        <span className={test.outcome === "not_run" ? "text-orbe-muted" : "font-semibold"} title={test.file}>
          <span className="sr-only">{heard}</span>
          {test.file.replace(/^tests\//, "")}
        </span>
        {test.about === undefined ? null : (
          <span className="text-xs text-orbe-muted">
            <Said text={test.about} />
          </span>
        )}
        {test.outcome === "not_run" ? <span className="text-xs text-orbe-muted">Not run this time</span> : null}
        {test.line === undefined ? null : (
          <span className="mt-0.5">
            <span className={look}>{`${at} ${test.line}: `}</span>
            <code className={CODE}>{test.command}</code>
          </span>
        )}
        {test.reason === undefined ? null : (
          <span className="text-xs">
            <Said text={test.reason} />
          </span>
        )}
        {problems.length === 0 ? null : <ul className={`${LIST} mt-1`}>{findings(problems)}</ul>}
      </div>
    </li>
  );
}

/** The card: each test and how it ended, what the run never checked, and what it left to know. A
 * press on a part's name points at the part, and a second press lets it go. */
export function TestBody({ tested, scene, pointed, point }: { tested: Tested | null; scene: SceneMessage; pointed: Ref | null; point: (ref: Ref | null) => void }) {
  if (tested === null || tested === "reading") return <p className="m-0 px-3.5 pb-3.5 text-sm text-orbe-muted">Reading the last test…</p>;
  const { tests = [], never_checked = [], not_checked = [], bench = [], accepted = [], expected = [], edited = [], not_driven = [] } = tested;
  const part = ({ ref, name }: TestedPart) => {
    const path = ref.slice(1).split(".");
    // A pin stands for its part, and a name of neither is only text.
    const drawn = path.some((_, k) => instanceAt(scene, path.slice(0, path.length - k)) !== undefined);
    if (!drawn) return <span className="py-1 font-semibold wrap-anywhere">{name}</span>;
    const on = pointed === ref;
    return (
      <button
        aria-label={`Point at ${name}`}
        aria-pressed={on}
        className="min-h-8 max-w-full rounded-2xl bg-orbe-field px-3 py-1 text-left text-sm font-semibold wrap-anywhere hover:bg-orbe-lift aria-pressed:bg-orbe-fg aria-pressed:text-orbe-ground pointer-coarse:min-h-10"
        data-testid="test-part"
        onClick={() => point(on ? null : ref)}
        type="button"
      >
        {name}
      </button>
    );
  };
  const parts = (list: readonly TestedPart[]) => (
    <ul className="m-0 flex list-none flex-wrap gap-1.5 p-0">
      {list.map((each) => (
        <li className="min-w-0 max-w-full" key={each.name}>
          {part(each)}
        </li>
      ))}
    </ul>
  );
  const findings = (list: readonly TestedFinding[], tint: string, code: string) =>
    list.map((each, k) => (
      <li className={`rounded-orbe px-3 py-2 wrap-anywhere ${tint}`} key={k}>
        <Said text={each.message} />
        <div className={`mt-0.5 font-orbe-mono text-xs ${code}`}>{each.code}</div>
        {each.why === undefined ? null : <div className="mt-0.5">Reason given: {each.why}</div>}
        {each.refs.length === 0 ? null : <div className="mt-1.5">{parts(each.refs)}</div>}
      </li>
    ));
  const problems = (list: readonly TestedFinding[]) => findings(list, "bg-orbe-bad/12", "text-orbe-bad");
  const notes = (title: string, list: readonly TestedFinding[]) =>
    list.length === 0 ? null : (
      <Section title={title}>
        <ul className={LIST}>{findings(list, "bg-orbe-field", "text-orbe-muted")}</ul>
      </Section>
    );
  const lines = (title: string, list: readonly string[]) =>
    list.length === 0 ? null : (
      <Section title={title}>
        <ul className={LIST}>
          {list.map((line) => (
            <li className="wrap-anywhere" key={line}>
              <Said text={line} />
            </li>
          ))}
        </ul>
      </Section>
    );
  return (
    <div className="flex flex-col gap-3.5 px-3.5 pb-3.5 pt-0.5 text-sm leading-snug" data-testid="test-card">
      {tested.why === undefined ? null : (
        <p className="m-0 wrap-anywhere" data-testid="test-why">
          <Said text={tested.why} />
        </p>
      )}
      {tested.next === undefined ? null : (
        <p className="m-0 wrap-anywhere" data-testid="test-next">
          <Said text={tested.next} />
        </p>
      )}
      {tests.length === 0 ? null : (
        <ul aria-label="Tests" className="m-0 flex list-none flex-col gap-2.5 p-0">
          {tests.map((test) => (
            <Test findings={problems} key={test.file} test={test} />
          ))}
        </ul>
      )}
      {never_checked.length === 0 ? null : (
        <Section hint="No test read these. Ask your agent to test them." title="Never checked">
          {parts(never_checked)}
        </Section>
      )}
      {lines("orbe could not check", not_checked)}
      {notes("Check on the bench", bench)}
      {notes("Accepted in the scene", accepted)}
      {notes("Expected by a test", expected)}
      {lines("Changed since the catalog published them", edited)}
      {not_driven.length === 0 ? null : <Section title="No test drove">{parts(not_driven)}</Section>}
    </div>
  );
}
