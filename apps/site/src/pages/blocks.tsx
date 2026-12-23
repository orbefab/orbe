import { cn } from "@orbe/brand/classes";
import { CHOSEN_BLOCKS, groupBlocks } from "../blocks";
import type { BlockCard } from "../data";
import { CARD_LINK, Group, ItemPicture, ItemWords, Lead, PageTitle, SIDE_LIST, SIDE_ROW } from "./layout";

/** The line under its name. The count and its word stay together. */
const facts = (block: BlockCard) => `${block.board} · ${block.wires.replace(" ", "\u00a0")}`;

/** The four over the groups, each with its picture on top. */
function ChosenBlocks({ blocks }: { blocks: readonly BlockCard[] }) {
  return (
    <ul className="grid grid-cols-2 gap-3 lg:grid-cols-4 lg:gap-4" data-testid="chosen">
      {blocks.map((block) => (
        <li key={block.name}>
          <a className={cn(CARD_LINK, "flex h-full min-w-0 flex-col lg:rounded-[24px]")} href={block.href}>
            <ItemPicture className="aspect-[3/2] w-full px-2.5 pt-3 lg:aspect-[8/5] lg:px-3.5 lg:pt-3.5" src={block.picture} />
            <ItemWords className="px-[15px] pt-2 pb-[15px] lg:px-5 lg:pt-2.5 lg:pb-[19px]" facts={facts(block)} name={block.title} />
          </a>
        </li>
      ))}
    </ul>
  );
}

/** Blocks with their pictures at the side, in one card on a phone. */
export function BlockList({ blocks }: { blocks: readonly BlockCard[] }) {
  return (
    <ul className={SIDE_LIST}>
      {blocks.map((block) => (
        <li data-block={block.name} key={block.name}>
          <a className={SIDE_ROW} href={block.href}>
            <ItemPicture className="h-[63px] w-[84px] flex-none lg:h-[93px] lg:w-[124px]" lazy src={block.picture} />
            <ItemWords facts={facts(block)} name={block.title} />
          </a>
        </li>
      ))}
    </ul>
  );
}

export function BlocksPage({ blocks }: { blocks: readonly BlockCard[] }) {
  const chosen = CHOSEN_BLOCKS.flatMap((name) => blocks.filter((block) => block.name === name));
  return (
    <>
      <PageTitle>Blocks</PageTitle>
      <Lead>Small circuits that work. Play one here, then make it yours.</Lead>
      {chosen.length === 0 ? null : (
        <Group title="Start with one of these">
          <ChosenBlocks blocks={chosen} />
        </Group>
      )}
      {groupBlocks(blocks).map((group) => (
        <Group id={group.id} key={group.id} title={group.name}>
          <BlockList blocks={group.blocks} />
        </Group>
      ))}
    </>
  );
}
