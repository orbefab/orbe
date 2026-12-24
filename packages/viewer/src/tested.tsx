// What the last `orbe test` run says of the build: the words on the Test chip, and the card a
// press on it opens. The session judges, and this only shows its message.

import { Check, CircleDashed, History, type LucideIcon, TriangleAlert } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import type { Ref, SceneMessage, TestedFinding, TestedMessage, TestedPart, TestedState } from "./protocol";
import { instanceAt } from "./refs";

/** The session's last word on the tests, or `reading` from a new scene until it comes. */
export type Tested = TestedMessage | "reading";

/** How each state reads on the chip. A clean build is as quiet as the chips beside it, a problem
 * is filled, and only what needs a look takes a colour. */
const LOOKS: Readonly<Record<TestedState, { icon: LucideIcon | null; look: string }>> = {
  clean: { icon: Check, look: "" },
  noted: { icon: null, look: "" },
  problems: { icon: TriangleAlert, look: "rounded-full bg-orbe-bad px-2 text-black" },
  unchecked: { icon: CircleDashed, look: "text-orbe-warn" },
  out_of_date: { icon: History, look: "text-orbe-fg" },
  untested: { icon: null, look: "" },
  no_project: { icon: null, look: "" },
};

/** The state in the verdict's words. The chip cuts a long one short, and the card has the room
 * to `wrap` it. */
function Label({ tested, wrap = false }: { tested: TestedMessage; wrap?: boolean }) {
  const { icon: Icon, look } = LOOKS[tested.state];
  return (
    <span className={`inline-flex min-w-0 items-center gap-1 ${look}`} data-state={tested.state} data-testid="test-label">
      {Icon === null ? null : <Icon aria-hidden="true" className="size-4 shrink-0" />}
      <span className={wrap ? "min-w-0 wrap-anywhere" : "truncate"}>{tested.label}</span>
    </span>
  );
}

/** What the chip says after its name. */
export function TestLabel({ tested }: { tested: Tested }) {
  return <span className="ml-1.5 inline-flex min-w-0 max-w-[15rem] font-normal">{tested === "reading" ? "…" : <Label tested={tested} />}</span>;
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

function Ago({ at_s }: { at_s: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), RECOUNT_MS);
    return () => window.clearInterval(timer);
  }, [at_s]);
  return (
    <time className="text-orbe-muted" data-testid="test-ago" dateTime={new Date(at_s * 1000).toISOString()} title={new Date(at_s * 1000).toLocaleString()}>
      {ago(at_s, now / 1000)}
    </time>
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

/** The card: what the last run found, what it never checked, and how long ago it ran. A press on
 * a part's name points at the part, and a second press lets it go. */
export function TestBody({ tested, scene, pointed, point }: { tested: Tested | null; scene: SceneMessage; pointed: Ref | null; point: (ref: Ref | null) => void }) {
  if (tested === null || tested === "reading") return <p className="m-0 px-3.5 pb-3.5 text-sm text-orbe-muted">Reading the last test…</p>;
  const { problems = [], failed = [], never_checked = [], not_run = [], not_checked = [], bench = [], accepted = [], not_driven = [] } = tested;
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
        {each.message}
        <div className={`mt-0.5 font-orbe-mono text-xs ${code}`}>{each.code}</div>
        {each.why === undefined ? null : <div className="mt-0.5">Reason given: {each.why}</div>}
        {each.refs.length === 0 ? null : <div className="mt-1.5">{parts(each.refs)}</div>}
      </li>
    ));
  const lines = (list: readonly string[]) =>
    list.map((line) => (
      <li className="font-orbe-mono text-xs leading-normal wrap-anywhere" key={line}>
        {line}
      </li>
    ));
  return (
    <div className="flex flex-col gap-3.5 px-3.5 pb-3.5 pt-0.5 text-sm leading-snug" data-testid="test-card">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
        <span className="min-w-0 max-w-full font-semibold">
          <Label tested={tested} wrap />
        </span>
        {tested.at_s === undefined ? null : <Ago at_s={tested.at_s} />}
      </div>
      {tested.why === undefined ? null : <p className="m-0 wrap-anywhere">{tested.why}</p>}
      {tested.next === undefined ? null : (
        <p className="m-0 text-orbe-muted" data-testid="test-next">
          {tested.next}
        </p>
      )}
      {problems.length === 0 ? null : (
        <Section title="Problems">
          <ul className={LIST}>{findings(problems, "bg-orbe-bad/12", "text-orbe-bad")}</ul>
        </Section>
      )}
      {failed.length === 0 ? null : (
        <Section title="Failed at">
          <ul className={LIST}>{lines(failed)}</ul>
        </Section>
      )}
      {never_checked.length === 0 ? null : (
        <Section hint="No test read these. Ask your agent to test them." title="Never checked">
          {parts(never_checked)}
        </Section>
      )}
      {not_run.length === 0 ? null : (
        <Section title="Tests not run">
          <ul className={LIST}>{lines(not_run)}</ul>
        </Section>
      )}
      {not_checked.length === 0 ? null : (
        <Section title="orbe could not check">
          <ul className={LIST}>
            {not_checked.map((line) => (
              <li className="wrap-anywhere" key={line}>
                {line}
              </li>
            ))}
          </ul>
        </Section>
      )}
      {bench.length === 0 ? null : (
        <Section title="Check on the bench">
          <ul className={LIST}>{findings(bench, "bg-orbe-field", "text-orbe-muted")}</ul>
        </Section>
      )}
      {accepted.length === 0 ? null : (
        <Section title="Accepted in the scene">
          <ul className={LIST}>{findings(accepted, "bg-orbe-field", "text-orbe-muted")}</ul>
        </Section>
      )}
      {not_driven.length === 0 ? null : <Section title="No test drove">{parts(not_driven)}</Section>}
    </div>
  );
}
