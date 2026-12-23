import { createFileRoute } from "@tanstack/react-router";
import { head, softwareApplicationJsonLd } from "../head";
import { DOCS_DESCRIPTION, WHAT_IT_IS } from "../llms";
import { DocsPage } from "../pages/docs";
import { at } from "../paths";

export const Route = createFileRoute("/")({
  head: () => head({ title: "Docs", description: DOCS_DESCRIPTION, path: at.home, jsonLd: softwareApplicationJsonLd(WHAT_IT_IS) }),
  component: DocsPage,
});
