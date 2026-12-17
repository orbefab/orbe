import { createFileRoute } from "@tanstack/react-router";
import { getHome } from "../data";
import { head, softwareApplicationJsonLd } from "../head";
import { HomePage } from "../pages/home";
import { at } from "../paths";

const DESCRIPTION = "orbe runs your firmware on simulated Arduino and ESP32-S3 boards, so your agent can test a project's circuit and code before you buy parts or build it.";

export const Route = createFileRoute("/")({
  loader: () => getHome(),
  head: () =>
    head({
      title: "Get orbe",
      description: DESCRIPTION,
      path: at.home,
      jsonLd: softwareApplicationJsonLd(DESCRIPTION),
    }),
  component: () => <HomePage home={Route.useLoaderData()} />,
});
