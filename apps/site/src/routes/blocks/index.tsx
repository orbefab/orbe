import { createFileRoute } from "@tanstack/react-router";
import { getBlocks } from "../../data";
import { head } from "../../head";
import { BlocksPage } from "../../pages/blocks";
import { at } from "../../paths";

export const Route = createFileRoute("/blocks/")({
  loader: () => getBlocks(),
  head: () =>
    head({
      title: "Blocks",
      description: "Working example circuits. Run one in your browser, or have your agent change it.",
      path: at.blocks,
    }),
  component: () => {
    const { blocks, parts } = Route.useLoaderData();
    return <BlocksPage blocks={blocks} parts={parts} />;
  },
});
