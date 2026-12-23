import { createFileRoute } from "@tanstack/react-router";
import { getPart } from "../../data";
import { breadcrumbJsonLd, head } from "../../head";
import { PartPage } from "../../pages/part";
import { at } from "../../paths";

export const Route = createFileRoute("/parts/$id")({
  loader: ({ params }) => getPart({ data: params.id }),
  head: ({ loaderData, params }) => {
    const record = loaderData?.item.record;
    const title = record?.title ?? params.id;
    const path = at.part(params.id);
    return head({
      title,
      description: record?.description ?? "",
      path,
      noindex: loaderData?.item.listed === false,
      markdown: true,
      jsonLd: breadcrumbJsonLd("Parts", title, path),
    });
  },
  component: () => <PartPage part={Route.useLoaderData()} />,
});
