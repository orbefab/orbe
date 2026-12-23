import { cn } from "@orbe/brand/classes";
import type { ReactNode } from "react";
import { BlockPlayer } from "../components/block-player";
import { BlockStage } from "../components/block-stage";
import type { BlockCircuit } from "../circuit";
import type { BlockCard, Linked } from "../data";
import { blockLicenseSummary, realTimeText } from "../format";
import { at } from "../paths";
import type { ReadmeRun } from "../readme";
import { type BlockRecord, type FileEntry, type Item } from "../records";
import { Files, LicenseBox } from "./files";
import { CARD_LINK, CliComing, Install, Lead, LINK, PageTitle, ROWS, Section } from "./layout";

export function BlockCards({ blocks }: { blocks: readonly BlockCard[] }) {
  return (
    <ul className="grid gap-4 sm:grid-cols-2">
      {blocks.map((block) => (
        <li data-block={block.name} key={block.name}>
          <a className={cn(CARD_LINK, "flex h-full min-w-0 flex-col")} href={at.block(block.name)}>
            {block.picture === null ? null : (
              <img
                alt=""
                className="block aspect-[4/3] w-full object-contain px-5 pt-5 max-sm:aspect-auto max-sm:h-48"
                data-testid="block-picture"
                decoding="async"
                height={360}
                loading="lazy"
                src={block.picture}
                width={480}
              />
            )}
            <span className="block p-5">
              <span className="font-medium">{block.title}</span>
              {block.description === undefined ? null : <span className="mt-2 block text-muted-foreground text-sm">{block.description}</span>}
              <span className="mt-4 block text-[15px] text-muted-foreground" data-scene-parts={block.parts}>{`${block.board}, ${block.parts} parts`}</span>
              {block.speed === null ? null : (
                <span className="mt-1 block text-[15px] text-muted-foreground" data-speed={block.speed}>
                  {realTimeText(block.speed)}
                </span>
              )}
            </span>
          </a>
        </li>
      ))}
    </ul>
  );
}

export function BlocksPage({ blocks }: { blocks: readonly BlockCard[] }) {
  return (
    <>
      <PageTitle>Blocks</PageTitle>
      <Lead>Small circuits that work. Play each one live in your browser.</Lead>
      <div className="mt-10">
        <BlockCards blocks={blocks} />
      </div>
    </>
  );
}

export interface BlockView {
  readonly item: Item<BlockRecord>;
  readonly links: Readonly<Record<string, Linked>>;
  readonly circuit: BlockCircuit;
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

function Readme({ paragraphs, files }: { paragraphs: BlockView["readme"]; files: readonly FileEntry[] }) {
  return (
    <div className="grid max-w-3xl gap-4 leading-relaxed" data-testid="readme">
      {paragraphs.map((paragraph) => {
        const [first] = paragraph;
        if (first?.kind === "fence")
          return (
            <pre className="min-w-0 overflow-x-auto rounded-2xl bg-screen px-[19px] py-[15px] font-mono text-screen-foreground text-sm" key={first.text}>
              {first.text}
            </pre>
          );
        return (
          <p key={paragraph.map((run) => run.text).join("")}>
            {paragraph.map((run, index): ReactNode => {
              if (run.kind === "code")
                return (
                  <code className="text-[0.88em]" key={index}>
                    {run.text}
                  </code>
                );
              if (run.kind === "link") {
                const coded = run.text.startsWith("`") && run.text.endsWith("`");
                const text = coded ? run.text.slice(1, -1) : run.text;
                const href = fileHref(run.href, files);
                if (href === undefined)
                  return coded ? (
                    <code className="text-[0.88em]" key={index}>
                      {text}
                    </code>
                  ) : (
                    text
                  );
                return (
                  <a className={LINK} href={href} key={index}>
                    {coded ? <code className="text-[0.88em]">{text}</code> : text}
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
  const title = (id: string) => links[id]?.title ?? id;
  return (
    <div>
      <ul className="border-border border-t" data-scene-parts={placed.length} data-testid="scene-parts">
        {placed.map((part) => (
          <li className="border-border border-b py-3" data-ref={part.ref} key={part.ref}>
            <div className="grid grid-cols-[4.5rem_minmax(0,1fr)] items-baseline gap-x-4">
              <span className="text-muted-foreground">{part.ref}</span>
              <span className="min-w-0">
                <a className={LINK} href={at.part(part.id)}>
                  {title(part.id)}
                </a>
                {part.values.length === 0 ? null : (
                  <span className="ml-2 break-words text-[15px] text-muted-foreground">{part.values.join(", ")}</span>
                )}
              </span>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}

function testText(tests: number): string {
  return tests === 1 ? "1 test" : `${tests} tests`;
}

function InstallSlot({ name }: { name: string }) {
  if (!__ORBE_SITE_INSTALL__) return <CliComing />;
  return <Install line={`orbe add ${name}`} />;
}

export function BlockPage({ block }: { block: BlockView }) {
  const { item, links, circuit } = block;
  const { record } = item;
  const title = (id: string) => links[id]?.title ?? id;
  return (
    <article className="min-w-0">
      <p className="text-[15px] text-muted-foreground">
        <a className="hover:text-foreground" href={at.blocks}>
          blocks
        </a>{" "}
        / {record.name}
      </p>
      <PageTitle className="mt-1.5">{record.title}</PageTitle>
      {record.description === undefined ? null : <p className="mt-4 max-w-3xl text-lg">{record.description}</p>}
      <p className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-[15px] text-muted-foreground">
        <span>
          on{" "}
          <a className={LINK} href={at.part(record.board)}>
            {title(record.board)}
          </a>
        </span>
        <span data-scene-parts={circuit.placed.length}>{circuit.placed.length} parts</span>
        <span>{testText(circuit.tests)}</span>
        {block.speed === null ? null : <span data-speed={block.speed}>{realTimeText(block.speed)}</span>}
      </p>

      <BlockStage install={<InstallSlot name={record.name} />} sources={circuit.sources}>
        <BlockPlayer
          hold={circuit.hold}
          name={record.name}
          registry={at.registry}
          summary={record.description}
          wasm={at.wasm}
        />
      </BlockStage>

      <Section title="How it works">
        <Readme files={record.files} paragraphs={block.readme} />
      </Section>

      <Section title="Parts in this circuit">
        <SceneParts circuit={circuit} links={links} />
      </Section>

      <div className={cn(ROWS, "mt-11 lg:mt-[60px]")}>
        <LicenseBox expression={record.license} summary={blockLicenseSummary(record.license)}>
          <Files expression={record.license} files={record.files} />
        </LicenseBox>
      </div>
    </article>
  );
}
