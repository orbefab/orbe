import type { ReactNode } from "react";
import { HomePlayer } from "../components/home-player";
import { useOpenOnHash } from "../components/use-open-on-hash";
import { INSTALL_COMMAND, START_MESSAGE, WHAT_IT_CHECKS } from "../llms";
import { at } from "../paths";
import { STARTER } from "../starter";
import { CliComing, Install } from "./layout";

export interface Home {
  /** How many Blocks and how many parts the catalog offers. */
  readonly blocks: number;
  readonly parts: number;
  /** The starter Block's picture, and the part Hold to press drives. */
  readonly picture: string | null;
  readonly hold: `@${string}` | null;
}

const LINK = "text-foreground underline decoration-input underline-offset-[3px] hover:text-brand hover:decoration-brand";

function Start({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mt-14 border-border border-t pt-7">
      <div className="grid max-w-[44rem] grid-cols-1 gap-3">
        <h2 className="font-medium text-xl">{title}</h2>
        {children}
      </div>
    </section>
  );
}

/** Get orbe. The home of orbefab.com is the entry; this page is how you install and run it. */
export function HomePage({ home }: { home: Home }) {
  return (
    <>
      <div className="grid grid-cols-1 items-center gap-8 lg:grid-cols-[minmax(0,1fr)_30rem] lg:gap-10">
        <div className="min-w-0">
          <p className="font-mono text-[0.6875rem] text-brand uppercase tracking-[0.16em]">Get orbe</p>
          <h1 className="mt-3 max-w-[20ch] font-medium text-[clamp(2rem,4vw,3rem)] leading-[1.1] tracking-tight">
            A hardware simulator for the AI agent you already use.
          </h1>
          <p className="mt-4 max-w-[42rem] text-[1.125rem] text-muted-foreground leading-relaxed">
            orbe runs your firmware on simulated Arduino and ESP32-S3 boards, so your agent can test a project's circuit and code before you buy parts or build it.
          </p>
        </div>
        <HomePlayer
          alt="A button and an LED on an Arduino Nano, wired on a breadboard."
          hold={home.hold}
          name={STARTER}
          picture={home.picture}
          playing="orbe is running this Nano's program in your browser. Hold the button to light the LED."
          registry={at.registry}
          wasm={at.wasm}
        />
      </div>
      <Start title="Start a project">
        {__ORBE_SITE_INSTALL__ ? (
          <>
            <p className="text-muted-foreground">
              Put your idea in place of <code className="font-mono">&lt;idea&gt;</code>, then give this message to your AI agent.
            </p>
            <Install lines={[START_MESSAGE]} note="For Linux x86_64, Linux arm64 and macOS arm64." wrap />
          </>
        ) : (
          <CliComing />
        )}
      </Start>

      <Start title="Or use it yourself">
        {__ORBE_SITE_INSTALL__ ? (
          <>
            <Install lines={[INSTALL_COMMAND]} />
            <p className="text-muted-foreground">
              A Block is a small circuit that works, with its scene file, firmware and tests. Add one to an empty folder, then check and test it.
            </p>
            <Install lines={[`orbe add ${STARTER}`, "orbe check scene.jsonc", "orbe test"]} />
            <p className="text-muted-foreground">Open it in 3D and run it. Close it when you are done.</p>
            <Install lines={["orbe open --headed", "orbe play"]} />
            <Install lines={["orbe close"]} />
          </>
        ) : (
          <CliComing />
        )}
      </Start>

      <Checks />

      <div className="mt-14 grid gap-4 sm:grid-cols-2">
        <a className="block border border-border p-5 transition-colors hover:border-brand" href={at.blocks}>
          <span className="font-medium">Blocks →</span>
          <span className="mt-2 block text-muted-foreground text-sm">
            {home.blocks} small circuits that work. Each one plays live in 3D in your browser.
          </span>
        </a>
        <a className="block border border-border p-5 transition-colors hover:border-brand" href={at.parts}>
          <span className="font-medium">Parts →</span>
          <span className="mt-2 block text-muted-foreground text-sm">{home.parts} parts in the catalog, from boards to resistors.</span>
        </a>
      </div>

      <Privacy />
    </>
  );
}

/** What orbe checks. README.md and llms.txt say the same. */
function Checks() {
  return (
    <section className="mt-14 border-border border-t pt-7" id="what-orbe-checks">
      <h2 className="font-medium text-xl">What orbe checks</h2>
      <p className="mt-3 max-w-[44rem] leading-relaxed">
        {WHAT_IT_CHECKS}{" "}
        <a className={LINK} href={at.parts}>
          Parts
        </a>{" "}
        lists them all.
      </p>
    </section>
  );
}

const CODE = "font-mono text-foreground";

/** What orbe sends when it counts installs, every value of it, and how to turn it off. It is
 * folded, and `/orbe/#privacy`, which README.md, the CLI and the docs link, opens it. */
function Privacy() {
  useOpenOnHash("privacy");
  const fact = (name: string, text: ReactNode) => (
    <li>
      <code className={CODE}>{name}</code> {text}
    </li>
  );
  return (
    <details className="mt-14 max-w-[44rem] border-border border-t pt-7 text-muted-foreground" id="privacy">
      <summary className="cursor-pointer text-foreground">
        <h2 className="inline font-medium text-xl">Privacy</h2>
      </summary>
      <div className="mt-3 grid gap-3">
        <p>
          orbe counts its installs anonymously. It adds a few facts to the requests its add, search, part and blocks commands already make to this
          registry. It opens no connection of its own, and it sends no ID, no file, no path and no text from your machine.
        </p>
        <p>
          Each request carries <code className={CODE}>X-Orbe-Env</code>, five values from fixed lists.
        </p>
        <ul className="grid list-disc gap-1 pl-5">
          {fact("os", "is linux, macos, windows or other.")}
          {fact("arch", "is x86_64, aarch64 or other.")}
          {fact("cmd", "is add, search, part, blocks or other.")}
          {fact("ci", "is 1 when a CI variable such as CI or GITHUB_ACTIONS is set, and 0 otherwise. Its value is never read.")}
          {fact(
            "agent",
            "is claude, codex, gemini, cursor, copilot, opencode, other or none, from AI_AGENT or the variable an agent sets in its commands.",
          )}
        </ul>
        <p>
          The request for the index also carries <code className={CODE}>X-Orbe-Count</code>, at most once a calendar week and never in CI. It is 1 in
          the first week since this install first reached the registry, 2 in weeks 2 to 4, 3 in weeks 5 to 24 and 4 after that. The two dates it needs
          stay in orbe's config folder, such as <code className={CODE}>~/.config/orbe/count</code>, and are never sent. An empty{" "}
          <code className={CODE}>count.lock</code> beside that file keeps two orbe commands run at once from counting the week twice. The first run that
          counts says so once on stderr.
        </p>
        <p>
          For each request the registry keeps these values, the kind of file, the name of a part or Block it holds, the{" "}
          <code className={CODE}>orbe/&lt;version&gt;</code> agent and the status, for three months. It reads no IP address and keeps no ID.
        </p>
        <p>
          <code className={CODE}>DO_NOT_TRACK=1</code> or <code className={CODE}>ORBE_NO_COUNT=1</code> turns the count off, and so does any other value of
          either, except 0 or an empty value, which leaves the count on. When it is off, orbe sends its requests without these headers and writes no file. A registry set with <code className={CODE}>ORBE_REGISTRY</code> never gets these headers.
        </p>
      </div>
    </details>
  );
}

export function NotFoundPage() {
  return (
    <>
      <div className="flex items-center gap-4">
        <p className="font-mono text-[0.625rem] text-brand uppercase tracking-[0.22em]">404 NOT FOUND</p>
        <span className="h-px max-w-24 flex-1 bg-border" />
      </div>
      <h1 className="mt-6 font-display font-normal text-[clamp(2.75rem,8vw,5.5rem)] leading-[0.98] tracking-[-0.04em]">Page not found.</h1>
      <p className="mt-5 max-w-xl text-lg text-muted-foreground">
        Try{" "}
        <a className={LINK} href={at.home}>
          Get orbe
        </a>
        ,{" "}
        <a className={LINK} href={at.blocks}>
          the Blocks
        </a>{" "}
        or{" "}
        <a className={LINK} href={at.parts}>
          the parts
        </a>
        .
      </p>
      <div className="mt-10">
        <a
          className="inline-flex h-12 items-center justify-center border border-brand bg-brand px-6 font-mono font-bold text-[0.8125rem] text-brand-foreground uppercase tracking-[0.06em] transition-transform [transition-timing-function:steps(3,end)] hover:translate-y-px active:translate-y-0.5"
          href="/"
        >
          Back home
        </a>
      </div>
    </>
  );
}
