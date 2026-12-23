import { cn } from "@orbe/brand/classes";
import type { BlockCard } from "../data";
import { realTimeText } from "../format";
import { at } from "../paths";
import { CARD_LINK, Lead, PageTitle } from "./layout";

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
