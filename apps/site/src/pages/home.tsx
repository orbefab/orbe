import type { ReactNode } from "react";
import buildPage from "../build-page.png";
import { HomePlayer } from "../components/home-player";
import { at } from "../paths";
import { LISTS, PROMISE, TELL_AGENT } from "../promise";
import { STARTER } from "../starter";
import { CliComing, Install } from "./layout";

export interface Home {
  /** How many Blocks and how many parts the catalog offers. */
  readonly blocks: number;
  readonly parts: number;
  /** The starter Block's picture, and the part Hold to press drives. */
  readonly picture: string | null;
  readonly hold: `@${string}` | null;
  /** The starter Block's scene.jsonc, the file the third step shows. */
  readonly scene: string;
}

const STEP = "grid grid-cols-1 gap-2 border-border border-t py-7 sm:grid-cols-[4rem_minmax(0,1fr)] sm:gap-x-4";

function Step({ n, title, children }: { n: string; title: string; children: ReactNode }) {
  return (
    <li className={STEP}>
      <span className="font-mono text-brand text-sm">{n}</span>
      <div className="grid min-w-0 max-w-[44rem] grid-cols-1 gap-3">
        <h2 className="font-medium text-xl">{title}</h2>
        {children}
      </div>
    </li>
  );
}

function SceneFile({ text }: { text: string }) {
  const lines = text.replace(/\n$/, "").split("\n");
  return (
    <div className="min-w-0 overflow-hidden border border-border bg-muted font-mono text-sm" data-testid="scene-file">
      <div className="flex justify-between gap-4 border-border border-b px-4 py-2 text-muted-foreground text-xs">
        <span>scene.jsonc</span>
        <span>{STARTER}</span>
      </div>
      <pre className="overflow-x-auto p-4 leading-6">
        {lines.map((line, index) => {
          const cut = line.indexOf("//");
          return (
            <div key={index}>
              <span className="mr-4 inline-block w-6 select-none text-right text-muted-foreground">{index + 1}</span>
              {cut < 0 ? (
                line
              ) : (
                <>
                  {line.slice(0, cut)}
                  <span className="text-muted-foreground">{line.slice(cut)}</span>
                </>
              )}
            </div>
          );
        })}
      </pre>
    </div>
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
      <div className="mt-8 grid border-border border-y sm:grid-cols-3">
        <div className="py-4 sm:pr-6">
          <p className="flex items-center gap-2 font-medium">
            <span className="inline-block size-[0.45rem] bg-brand" />
            Any agent
          </p>
          <p className="mt-2 text-[0.9375rem] text-muted-foreground leading-normal">Use the AI agent you already have, on your own subscription.</p>
        </div>
        <div className="border-border py-4 max-sm:border-t sm:border-l sm:px-6">
          <p className="flex items-center gap-2 font-medium">
            <span className="inline-block size-[0.45rem] bg-brand" />
            Agent first
          </p>
          <p className="mt-2 text-[0.9375rem] text-muted-foreground leading-normal">
            Every step is a command an agent can run, and <code className="font-mono">orbe skills get core</code> tells it how.
          </p>
        </div>
        <div className="border-border py-4 max-sm:border-t sm:border-l sm:pl-6">
          <p className="flex items-center gap-2 font-medium">
            <span className="inline-block size-[0.45rem] bg-brand" />
            Headless or live
          </p>
          <p className="mt-2 text-[0.9375rem] text-muted-foreground leading-normal">
            In a terminal for the agent, or live in 3D for you, on every Block page.
          </p>
        </div>
      </div>

      <ol className="mt-14 list-none border-border border-b">
        <Step n="01" title="Install orbe">
          {__ORBE_SITE_INSTALL__ ? (
            <Install
              lines={["curl -fsSL https://orbefab.com/orbe/install.sh | sh"]}
              note="For Linux x86_64, Linux arm64 and macOS arm64."
            />
          ) : (
            <CliComing />
          )}
        </Step>
        <Step n="02" title="Tell your agent">
          {__ORBE_SITE_INSTALL__ ? (
            <>
              <Install lines={[TELL_AGENT]} wrap />
              <p className="text-muted-foreground">
                Paste this to your agent, after what you want to build. The command prints how to use the orbe you installed.
              </p>
            </>
          ) : (
            <CliComing />
          )}
        </Step>
        <Step n="03" title="Start from a Block">
          {__ORBE_SITE_INSTALL__ ? (
            <>
              <p className="text-muted-foreground">
                A Block is a small circuit that works: a scene file, its firmware and its tests. In an empty folder, <code className="font-mono">orbe add</code>{" "}
                copies one in.
              </p>
              <Install lines={[`orbe add ${STARTER}`]} />
              <details>
                <summary className="cursor-pointer text-muted-foreground text-sm hover:text-foreground">See the scene file, which describes the circuit</summary>
                <div className="mt-3">
                  <SceneFile text={home.scene} />
                </div>
              </details>
            </>
          ) : (
            <CliComing />
          )}
        </Step>
        <Step n="04" title="Check it and test it">
          {__ORBE_SITE_INSTALL__ ? (
            <>
              <Install lines={["orbe check scene.jsonc"]} />
              <Install lines={["orbe test"]} />
              <p className="text-muted-foreground">Runs the firmware and the Block&apos;s tests.</p>
            </>
          ) : (
            <CliComing />
          )}
        </Step>
        <Step n="05" title="Watch it">
          {__ORBE_SITE_INSTALL__ ? (
            <>
              <Install lines={["orbe open --headed"]} />
              <Install lines={["orbe play"]} />
              <Install lines={["orbe close"]} />
              <p className="text-muted-foreground">Opens the circuit in 3D, runs time, then closes the session.</p>
            </>
          ) : (
            <CliComing />
          )}
        </Step>
      </ol>

      <BuildPage />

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

/** The first wires of the starter Block, as `orbe facts` prints them and build-page.png shows them. */
const WIRES = [
  ["1", "#d12b2b", "red", "a12", "pin 5V", "bottom + rail"],
  ["2", "#161616", "black", "a14", "pin GND", "bottom - rail"],
  ["3", "#d12b2b", "red", "a20", "the button", "bottom + rail"],
  ["4", "#2f5fd0", "blue", "j11", "pin D2", "j22, the button"],
] as const;

/** A piece of a page an agent writes to build from, with a picture `orbe draw` made. */
function BuildPage() {
  return (
    <section className="mt-14" data-testid="build-page">
      <h2 className="font-medium text-xl">A page to build from</h2>
      <p className="mt-3 max-w-[44rem] text-muted-foreground">
        Once the tests pass, ask your agent for build instructions. orbe gives it each hole and each wire of the scene, and draws the pictures. Your
        agent writes the page, to read on a phone or to print. This is one step of such a page.
      </p>
      <div className="mt-5 grid grid-cols-1 items-center gap-6 border border-border bg-white p-4 text-[#111111] sm:p-6 md:grid-cols-2">
        <img
          alt="A breadboard with a Nano, a button and a resistor. Four numbered wires go between their holes."
          className="h-auto w-full border border-[#d3d3d7]"
          decoding="async"
          height={373}
          loading="lazy"
          src={buildPage}
          width={540}
        />
        <table className="w-full border-collapse text-left text-sm">
          <thead>
            <tr className="border-[#d3d3d7] border-b text-[#5b5b63] text-xs">
              <th className="py-2 pr-3 font-medium">No.</th>
              <th className="py-2 pr-3 font-medium">Wire</th>
              <th className="py-2 pr-3 font-medium">From</th>
              <th className="py-2 font-medium">To</th>
            </tr>
          </thead>
          <tbody>
            {WIRES.map(([number, colour, word, hole, pin, to]) => (
              <tr className="border-[#d3d3d7] border-b align-top" key={number}>
                <td className="py-2 pr-3">{number}</td>
                <td className="whitespace-nowrap py-2 pr-3">
                  <span className="mr-1.5 inline-block size-3 rounded-[3px]" style={{ background: colour }} />
                  {word}
                </td>
                <td className="py-2 pr-3">
                  <b className="font-mono">{hole}</b>, {pin}
                </td>
                <td className="py-2">{to}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

/** What orbe promises, and the three lists of where that stops. README.md says the same. */
function Checks() {
  return (
    <section className="mt-14 border-border border-t pt-7" id="what-orbe-checks">
      <h2 className="font-medium text-xl">What orbe checks</h2>
      <p className="mt-3 max-w-[44rem] leading-relaxed" data-testid="promise">
        {PROMISE}
      </p>
      <div className="mt-7 grid gap-x-8 gap-y-7 md:grid-cols-3">
        {LISTS.map(({ title, items }) => (
          <div key={title}>
            <h3 className="flex items-center gap-2 font-medium">
              <span className="inline-block size-[0.45rem] bg-brand" />
              {title}
            </h3>
            <ul className="mt-2 grid list-disc gap-2 pl-4 text-[0.9375rem] text-muted-foreground leading-normal">
              {items.map((item) => (
                <li key={item}>{item}</li>
              ))}
            </ul>
          </div>
        ))}
      </div>
    </section>
  );
}

const CODE = "font-mono text-foreground";

/** What orbe sends when it counts installs, every value of it, and how to turn it off. */
function Privacy() {
  const fact = (name: string, text: ReactNode) => (
    <li>
      <code className={CODE}>{name}</code> {text}
    </li>
  );
  return (
    <section className="mt-14 grid max-w-[44rem] gap-3 border-border border-t pt-7 text-muted-foreground" id="privacy">
      <h2 className="font-medium text-foreground text-xl">Privacy</h2>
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
    </section>
  );
}

export function NotFoundPage() {
  const link = "text-foreground underline decoration-input underline-offset-[3px] hover:text-brand hover:decoration-brand";
  return (
    <>
      <div className="flex items-center gap-4">
        <p className="font-mono text-[0.625rem] text-brand uppercase tracking-[0.22em]">404 NOT FOUND</p>
        <span className="h-px max-w-24 flex-1 bg-border" />
      </div>
      <h1 className="mt-6 font-display font-normal text-[clamp(2.75rem,8vw,5.5rem)] leading-[0.98] tracking-[-0.04em]">Page not found.</h1>
      <p className="mt-5 max-w-xl text-lg text-muted-foreground">
        Try{" "}
        <a className={link} href={at.home}>
          Get orbe
        </a>
        ,{" "}
        <a className={link} href={at.blocks}>
          the Blocks
        </a>{" "}
        or{" "}
        <a className={link} href={at.parts}>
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
