import type { BlockCard } from "../blocks";
import { PartSearch } from "../components/part-search";
import type { Listed } from "../data";
import { Lead, PageTitle } from "./layout";

export function PartsPage({ parts, blocks }: { parts: readonly Listed[]; blocks: readonly BlockCard[] }) {
  return (
    <>
      <PageTitle>Parts</PageTitle>
      <Lead>Real parts with their pins, ratings and 3D models.</Lead>
      <PartSearch blocks={blocks} parts={parts} />
    </>
  );
}
