import { cn, FOCUS } from "@orbe/brand/classes";
import { LIMITS } from "@orbe/brand/links";
import { INSTALL } from "@orbe/brand/message";
import type { ReactNode } from "react";
import { WHAT_IT_CHECKS } from "../llms";
import { at } from "../paths";
import { CliComing, Command, Fold, Lead, LINK, PageTitle, ROWS } from "./layout";

const SECTIONS = [
  { id: "install", title: "Install" },
  { id: "ask", title: "Ask your agent" },
  ...(__ORBE_SITE_INSTALL__ ? [{ id: "update", title: "Update or remove" }] : []),
  { id: "wrong", title: "If something goes wrong" },
  { id: "what-orbe-checks", title: "What orbe checks" },
];

/** What a person says to their agent, and what they get. */
const ASK = [
  ["Show me the circuit in 3D.", "It opens in your browser and runs live. Press the buttons and turn the knobs."],
  ["What do I need to buy?", "A list of the parts, with a shop link for most of them."],
  ["Write the steps to build it.", "A page with pictures, one step at a time, for your phone or to print."],
  ["Test it with the button held down.", "It runs that test on your circuit and tells you what happened."],
  ["Update the parts in this project.", "It gets the newest versions. A part you changed stays as it is."],
] as const;

/** Docs: the few things a person does themselves. */
export function DocsPage() {
  return (
    <>
      <PageTitle>Docs</PageTitle>
      <Lead>Your agent runs orbe for you. This page is for the few things you do yourself.</Lead>
      <div className="lg:mt-12 lg:grid lg:grid-cols-[200px_minmax(0,760px)] lg:gap-[72px]">
        <nav aria-label="On this page" className="sticky top-7 self-start text-base max-lg:hidden">
          {[...SECTIONS, { id: "privacy", title: "Privacy" }].map(({ id, title }) => (
            <a className={cn("block py-1.5 text-muted-foreground hover:text-foreground", FOCUS)} href={`#${id}`} key={id}>
              {title}
            </a>
          ))}
        </nav>
        <div className="min-w-0 [&>section:first-child]:mt-[30px] lg:[&>section:first-child]:mt-0">
          <Part id="install">
            {__ORBE_SITE_INSTALL__ ? (
              <>
                <Command stacked testId="install" text={INSTALL} />
                <p className="mt-3 text-[15px] text-muted-foreground">
                  For Linux, or a Mac with Apple silicon. Your agent can install it too.{" "}
                  <a className={LINK} href="/#start">
                    Get the message to paste
                  </a>
                </p>
              </>
            ) : (
              <CliComing />
            )}
          </Part>

          <Part id="ask">
            <ul className={ROWS}>
              {ASK.map(([say, get]) => (
                <li className="grid gap-x-5 gap-y-px px-5 pt-[13px] pb-3.5 sm:grid-cols-[290px_minmax(0,1fr)]" key={say}>
                  <b className="font-semibold">“{say}”</b>
                  <span className="text-muted-foreground">{get}</span>
                </li>
              ))}
            </ul>
            <p className="mt-3 text-[15px] text-muted-foreground">
              Your tests can run on every push too.{" "}
              <a className={LINK} href="https://github.com/orbefab/orbe/blob/main/docs/ci.md">
                Run them on GitHub
              </a>
            </p>
          </Part>

          {__ORBE_SITE_INSTALL__ ? <UpdateOrRemove /> : null}

          <Part id="wrong">
            <div className={ROWS}>
              {__ORBE_SITE_INSTALL__ ? (
                <>
                  <Fold title="“orbe: command not found”">
                    <p>
                      orbe is in <Code>~/.local/bin</Code>, and your terminal does not look there yet. This line fixes it for the terminal you have open.
                      Add it to your shell’s start file, such as <Code>~/.bashrc</Code> or <Code>~/.zshrc</Code>, to keep it.
                    </p>
                    <div className="mt-3">
                      <Command text={'export PATH="$HOME/.local/bin:$PATH"'} />
                    </div>
                  </Fold>
                  <Fold title="The install does not finish">
                    <p>
                      orbe needs Linux from the last few years, such as Ubuntu 22.04 or Debian 12, or a Mac with Apple silicon. The last line the installer
                      prints says what stopped it.
                    </p>
                  </Fold>
                </>
              ) : null}
              <Fold title="orbe does not have my part">
                <p>
                  Give your agent the datasheet and say “Make this part for orbe.” It makes the part in your project, and tells you what orbe can check
                  about it.{" "}
                  <a className={cn(LINK, "text-foreground")} href="https://github.com/orbefab/orbe/blob/main/docs/parts.md">
                    Parts of your own
                  </a>
                </p>
              </Fold>
              <Fold title="It plays slowly">
                <p>A busy circuit can play slower than the real one. The results are the same, only slower.</p>
              </Fold>
              <Fold title="Something else">
                <p>
                  Ask your agent first. orbe’s messages say what to do next. If that does not help,{" "}
                  <a className={cn(LINK, "text-foreground")} href="https://github.com/orbefab/orbe/issues">
                    tell us on GitHub
                  </a>
                  .
                </p>
              </Fold>
            </div>
          </Part>

          <Part id="what-orbe-checks">
            <p>
              {WHAT_IT_CHECKS}{" "}
              <a className={LINK} href={at.parts}>
                Parts
              </a>{" "}
              lists them all.
            </p>
            <p className="mt-2.5">
              <a className={LINK} href={LIMITS.href}>
                {LIMITS.title}
              </a>
            </p>
          </Part>

          <Privacy />
        </div>
      </div>
    </>
  );
}

const TITLE = "font-semibold text-[23px] leading-[1.2] tracking-[-0.02em] lg:text-[26px]";

function Part({ id, children }: { id: string; children: ReactNode }) {
  return (
    <section className="mt-12 scroll-mt-6 lg:mt-14" id={id}>
      <h2 className={TITLE}>{SECTIONS.find((section) => section.id === id)?.title}</h2>
      <div className="mt-3.5">{children}</div>
    </section>
  );
}

function Code({ children }: { children: ReactNode }) {
  return <code className="wrap-anywhere text-[0.88em] text-foreground">{children}</code>;
}

/** The folders are the ones `config_dir` and `cache_dir` in apps/orbe/src name. */
function UpdateOrRemove() {
  return (
    <Part id="update">
      <p>To update, run the install line again. It puts the newest orbe in place of yours.</p>
      <div className={cn(ROWS, "mt-3.5")}>
        <Fold title="Remove orbe">
          <div className="grid gap-3">
            <p>On Linux:</p>
            <Command text={"rm -f ~/.local/bin/orbe ~/.local/bin/THIRD_PARTY_LICENSES\nrm -rf ~/.cache/orbe ~/.config/orbe"} />
            <p>On a Mac:</p>
            <Command
              text={
                "rm -f ~/.local/bin/orbe ~/.local/bin/THIRD_PARTY_LICENSES\nrm -rf ~/Library/Caches/orbe ~/Library/Application\\ Support/orbe"
              }
            />
            <p>Your projects stay where they are.</p>
          </div>
        </Fold>
      </div>
    </Part>
  );
}

/** What orbe sends when it counts installs, every value of it, and how to turn it off. The installer
 * and orbe print a link to `#privacy`. The id is inside the fold, so the browser opens the fold for
 * that link, with JavaScript or without. */
function Privacy() {
  const fact = (name: string, text: ReactNode) => (
    <li>
      <Code>{name}</Code> {text}
    </li>
  );
  return (
    <section className="mt-12 lg:mt-14">
      <div className={ROWS}>
        <Fold data-testid="privacy" title={<h2 className={cn(TITLE, "text-[21px] lg:text-[21px]")}>Privacy</h2>}>
          <div className="grid scroll-mt-20 gap-3" id="privacy">
            <p>
              orbe counts its installs anonymously. It adds a few facts to the requests its add, search, part and update commands
              already make to this registry. It opens no connection of its own, and it sends no ID, no file, no path and no text from your machine.
            </p>
            <p>
              Each request carries <Code>X-Orbe-Env</Code>, five values from fixed lists.
            </p>
            <ul className="grid list-disc gap-1 pl-5">
              {fact("os", "is linux, macos, windows or other.")}
              {fact("arch", "is x86_64, aarch64 or other.")}
              {fact("cmd", "is add, search, part or other, which update and part copy send. orbe 1.1.0 and older also send blocks.")}
              {fact("ci", "is 1 when a CI variable such as CI or GITHUB_ACTIONS is set, and 0 otherwise. Its value is never read.")}
              {fact(
                "agent",
                "is claude, codex, gemini, cursor, copilot, opencode, other or none, from AI_AGENT or the variable an agent sets in its commands.",
              )}
            </ul>
            <p>
              The request for the index also carries <Code>X-Orbe-Count</Code>, at most once a calendar week and never in CI. It is 1 in the first week
              since this install first reached the registry, 2 in weeks 2 to 4, 3 in weeks 5 to 24 and 4 after that. The two dates it needs stay in orbe's
              config folder, such as <Code>~/.config/orbe/count</Code>, and are never sent. An empty <Code>count.lock</Code> beside that file keeps two orbe
              commands run at once from counting the week twice. The first run that counts says so once on stderr.
            </p>
            <p>
              For each request the registry keeps these values, the kind of file, the name of a part or Block it holds, the{" "}
              <Code>orbe/&lt;version&gt;</Code> agent and the status, for three months. It reads no IP address and keeps no ID.
            </p>
            <p>
              <Code>DO_NOT_TRACK=1</Code> or <Code>ORBE_NO_COUNT=1</Code> turns the count off, and so does any other value of either, except 0 or an empty
              value, which leaves the count on. When it is off, orbe sends its requests without these headers and writes no file. A registry set with{" "}
              <Code>ORBE_REGISTRY</Code> never gets these headers.
            </p>
          </div>
        </Fold>
      </div>
    </section>
  );
}
