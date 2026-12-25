import { cn } from "@orbe/brand/classes";
import { Fragment } from "react";
import type { BlockCard, ShownCard } from "../blocks";
import { BlockSearch } from "../components/block-search";
import type { NamedPart } from "../data";
import { CARD_LINK, ItemPicture, ItemWords, Lead, PageTitle, SIDE_LIST, SIDE_ROW } from "./layout";

/** The line under a card's name. Each board, and the count of wires with its word, stays on one line. */
function Facts({ of }: { of: readonly string[] }) {
  return of.map((fact, index) => (
    <Fragment key={fact}>
      {index === 0 ? null : " · "}
      <span className="whitespace-nowrap">{fact}</span>
    </Fragment>
  ));
}

/** The ones over the groups, each with its picture on top. */
export function ChosenBlocks({ blocks }: { blocks: readonly ShownCard[] }) {
  return (
    <ul className="grid grid-cols-2 gap-3 lg:grid-cols-4 lg:gap-4" data-testid="chosen">
      {blocks.map((block) => (
        <li key={block.name}>
          <a className={cn(CARD_LINK, "flex h-full min-w-0 flex-col lg:rounded-[24px]")} href={block.href}>
            <ItemPicture className="aspect-[3/2] w-full px-2.5 pt-3 lg:aspect-[8/5] lg:px-3.5 lg:pt-3.5" src={block.picture} />
            <ItemWords className="px-[15px] pt-2 pb-[15px] lg:px-5 lg:pt-2.5 lg:pb-[19px]" facts={<Facts of={block.facts} />} name={block.title} />
          </a>
        </li>
      ))}
    </ul>
  );
}

/** Blocks with their pictures at the side, in one card on a phone. */
export function BlockList({ blocks }: { blocks: readonly ShownCard[] }) {
  return (
    <ul className={SIDE_LIST}>
      {blocks.map((block) => (
        <li data-block={block.name} key={block.name}>
          <a className={SIDE_ROW} href={block.href}>
            <ItemPicture className="h-[63px] w-[84px] flex-none lg:h-[93px] lg:w-[124px]" lazy src={block.small} />
            <ItemWords facts={<Facts of={block.facts} />} name={block.title} />
          </a>
        </li>
      ))}
    </ul>
  );
}

export function BlocksPage({ blocks, parts }: { blocks: readonly BlockCard[]; parts: readonly NamedPart[] }) {
  return (
    <>
      <PageTitle>Blocks</PageTitle>
      <Lead>Working example circuits. Run one here, or have your agent change it.</Lead>
      <BlockSearch blocks={blocks} parts={parts} />
    </>
  );
}
