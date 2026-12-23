import { createFileRoute } from "@tanstack/react-router";
import { getBlock } from "../../data";
import { breadcrumbJsonLd, head } from "../../head";
import { BlockPage } from "../../pages/block";
import { at } from "../../paths";

export const Route = createFileRoute("/blocks/$id")({
  loader: ({ params }) => getBlock({ data: params.id }),
  head: ({ loaderData, params }) => {
    const record = loaderData?.item.record;
    const title = record?.title ?? params.id;
    const path = at.block(params.id);
    return head({
      title,
      description: record?.description ?? record?.title ?? "",
      path,
      ...(loaderData?.link ? { picture: { path: loaderData.link, alt: `${title}, running in orbe.` } } : {}),
      markdown: true,
      jsonLd: breadcrumbJsonLd("Blocks", title, path),
    });
  },
  component: () => <BlockPage block={Route.useLoaderData()} />,
});
