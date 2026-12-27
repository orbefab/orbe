import { cn } from "@orbe/brand/classes";
import type { Idea } from "@orbe/brand/message";
import { MessageCard } from "@orbe/brand/message-card";
import type { ReactNode } from "react";
import { blockGroupName, type BlockGroupId, shortTitle, wiresText } from "../blocks";
import type { BlockCircuit } from "../circuit";
import { CircuitStage } from "../components/circuit-stage";
import { EmbedButton } from "../components/embed-button";
import { LiveCircuit } from "../components/live-circuit";
import type { Scene } from "../components/stage";
import { type ShownNeed, WhatYouNeed } from "../components/what-you-need";
import type { Linked } from "../data";
import { blockLicenseSummary, realTimeText } from "../format";
import { at } from "../paths";
import type { ReadmeRun } from "../readme";
import type { BlockRecord, FileEntry, Item } from "../records";
import { Files, LicenseBox } from "./files";
import { CliComing, Crumb, Fold, Install, LINK, PageTitle, ROWS, Section, SWITCH, SWITCH_CHOICE } from "./layout";

export interface BlockView {
  readonly item: Item<BlockRecord>;
  readonly links: Readonly<Record<string, Linked>>;
  readonly circuit: BlockCircuit;
  readonly group: BlockGroupId;
  /** The board's name, such as "Arduino Nano". */
  readonly board: string;
  readonly wires: number;
  /** The page of the same Block on each of its boards, this one included. */
  readonly boards: readonly { readonly name: string; readonly board: string; readonly href: string }[];
  /** What to get for it, what else it takes, and when its shop links were last looked at. */
  readonly needs: readonly ShownNeed[];
  readonly also: string | null;
  readonly checked: string | null;
  /** The Block's picture, or null when it has none. */
  readonly picture: string | null;
  /** Its pictures of the live view, or null when it has none. */
  readonly scene: Scene | null;
  /** The address of its pack. */
  readonly pack: string;
  /** The project that starts from it, then the Block as it is. */
  readonly ideas: readonly [Idea, Idea];
  readonly readme: readonly (readonly ReadmeRun[])[];
  /** Its speed on the CI runner when below real time, or null. */
  readonly speed: number | null;
}

/** Where a README link goes. A web or mail address stays as written. Any other target is a
 * file of the Block, or no link. */
function fileHref(href: string, files: readonly FileEntry[]): string | undefined {
  if (/^(https?:\/\/|mailto:)/i.test(href)) return href;
  const file = files.find((entry) => entry.path === href);
  return file === undefined ? undefined : at.file(file.sha256);
}

function Code({ children }: { children: string }) {
  return <code className="wrap-anywhere text-[0.88em] text-foreground">{children}</code>;
}

function Readme({ paragraphs, files }: { paragraphs: BlockView["readme"]; files: readonly FileEntry[] }) {
  return (
    <div className="grid gap-3" data-testid="readme">
      {paragraphs.map((paragraph) => {
        const [first] = paragraph;
        if (first?.kind === "fence")
          return (
            <pre
              className="min-w-0 overflow-x-auto rounded-2xl bg-screen px-[19px] py-[15px] font-medium font-mono text-screen-foreground text-sm"
              key={first.text}
            >
              {first.text}
            </pre>
          );
        return (
          <p key={paragraph.map((run) => run.text).join("")}>
            {paragraph.map((run, index): ReactNode => {
              if (run.kind === "code") return <Code key={index}>{run.text}</Code>;
              if (run.kind === "link") {
                const coded = run.text.startsWith("`") && run.text.endsWith("`");
                const text = coded ? run.text.slice(1, -1) : run.text;
                const href = fileHref(run.href, files);
                const shown = coded ? <Code key={index}>{text}</Code> : text;
                if (href === undefined) return shown;
                return (
                  <a className={cn(LINK, "text-foreground")} href={href} key={index}>
                    {shown}
                  </a>
                );
              }
              return run.text;
            })}
          </p>
        );
      })}
    </div>
  );
}

function SceneParts({ circuit, links }: { circuit: BlockCircuit; links: BlockView["links"] }) {
  const { placed } = circuit;
  return (
    <ul className="[&>*+*]:border-t" data-scene-parts={placed.length} data-testid="scene-parts">
      {placed.map((part) => (
        <li
          className="grid gap-x-5 px-5 py-[11px] max-[359px]:px-3.5 sm:grid-cols-[90px_minmax(0,1fr)_minmax(0,auto)]"
          data-ref={part.ref}
          key={part.ref}
        >
          <span className="text-muted-foreground max-sm:text-[15px]">
            <code className="text-[0.88em]">{part.ref}</code>
          </span>
          <span className="min-w-0">
            <a className={LINK} href={at.part(part.id)}>
              {links[part.id]?.title ?? part.id}
            </a>
          </span>
          {part.values.length === 0 ? null : <span className="wrap-anywhere text-muted-foreground sm:text-right">{part.values.join(", ")}</span>}
        </li>
      ))}
    </ul>
  );
}

const MAKE_IT_YOURS = "Make it yours";

/** The message for the agent, with this Block in it. */
function MakeItYours({ name, ideas }: { name: string; ideas: BlockView["ideas"] }) {
  const title = "font-[650] text-[23px] leading-[1.15] tracking-[-0.025em]";
  if (!__ORBE_SITE_INSTALL__)
    return (
      <div className="rounded-[26px] bg-card px-[18px] pt-[22px] pb-[18px] shadow-[0_0_0_1px_var(--border)] lg:px-7 lg:pt-[26px]">
        <h2 className={cn(title, "mb-1.5")}>{MAKE_IT_YOURS}</h2>
        <CliComing />
      </div>
    );
  return (
    <MessageCard block={name} ideas={ideas}>
      <h2 className={title}>{MAKE_IT_YOURS}</h2>
      <p className="mt-[5px] mb-4 text-[15.5px] text-muted-foreground leading-[1.45]">
        Paste this into your agent. It installs orbe, a free simulator, and starts from this circuit.
      </p>
    </MessageCard>
  );
}

export function BlockPage({ block }: { block: BlockView }) {
  const { item, links, circuit, group } = block;
  const { record } = item;
  const add = `orbe add ${record.name}`;
  const onBoards = block.boards.length > 1;
  return (
    <article className="min-w-0">
      <Crumb group={{ href: `${at.blocks}#${group}`, label: blockGroupName(group) }} list={{ href: at.blocks, label: "Blocks" }} />
      <PageTitle>{shortTitle(record.title)}</PageTitle>
      <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-2.5 text-muted-foreground">
        {onBoards ? (
          <nav aria-label="Board" className={cn(SWITCH, "text-[15px]")}>
            {block.boards.map(({ name, board, href }) => (
              <a aria-current={name === record.name ? "page" : undefined} className={cn(SWITCH_CHOICE, "px-3.5 pt-[5px] pb-1.5")} href={href} key={name}>
                {board}
              </a>
            ))}
          </nav>
        ) : null}
        <p data-testid="about">
          {[...(onBoards ? [] : [block.board]), wiresText(block.wires), ...(circuit.tests > 0 ? ["tested in orbe"] : [])].join(" · ")}
        </p>
        <EmbedButton id={record.name} title={record.title} />
      </div>

      <div className="mt-5 grid grid-cols-[minmax(0,1fr)] gap-4 lg:mt-6 lg:grid-cols-[minmax(0,1fr)_464px] lg:gap-5">
        <CircuitStage sources={circuit.sources}>
          <LiveCircuit
            alt={record.description ?? record.title}
            name={record.name}
            pack={block.pack}
            picture={block.picture}
            registry={at.registry}
            scene={block.scene}
            wasm={at.wasm}
          />
        </CircuitStage>
        <MakeItYours ideas={block.ideas} name={record.name} />
      </div>

      <Section id="needs" title="What you need">
        <WhatYouNeed also={block.also} checked={block.checked} needs={block.needs} />
      </Section>

      <div className={cn(ROWS, "mt-11 lg:mt-[60px]")}>
        <Fold title="How it works">
          <div className="grid max-w-[760px] gap-3">
            {record.description === undefined ? null : <p data-testid="summary">{record.description}</p>}
            <Readme files={record.files} paragraphs={block.readme} />
            {block.speed === null ? null : <p data-speed={block.speed}>In orbe it {realTimeText(block.speed)}.</p>}
          </div>
        </Fold>
        {__ORBE_SITE_INSTALL__ ? (
          <Fold side={<code className="text-[0.88em]">{add}</code>} title="Add it yourself">
            <p>In an empty folder, this writes the circuit, the sketch and its test.</p>
            <div className="my-3 max-w-[460px]">
              <Install line={add} />
            </div>
            <p>
              Need orbe first?{" "}
              <a className={cn(LINK, "text-foreground")} href={`${at.home}#install`}>
                Install it
              </a>
            </p>
          </Fold>
        ) : null}
        <Fold flush side="The name of each part in scene.jsonc" title="Names in the code">
          <SceneParts circuit={circuit} links={links} />
        </Fold>
        <LicenseBox expression={record.license} summary={blockLicenseSummary(record.license)}>
          <Files expression={record.license} files={record.files} />
        </LicenseBox>
      </div>
    </article>
  );
}
