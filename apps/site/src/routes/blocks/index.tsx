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
      description: "Small circuits that work. Play one in your browser, then make it yours.",
      path: at.blocks,
    }),
  component: () => {
    const { blocks, parts } = Route.useLoaderData();
    return <BlocksPage blocks={blocks} parts={parts} />;
  },
});
