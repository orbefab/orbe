import { GITHUB } from "@orbe/brand/links";
import { createFileRoute } from "@tanstack/react-router";
import { Agents } from "../components/agents";
import { Boards } from "../components/boards";
import { Closing } from "../components/closing";
import { Conversation } from "../components/conversation";
import { Hero } from "../components/hero";
import { Projects } from "../components/projects";
import { StartProject } from "../components/start";
import { ABOUT, SEARCH } from "../lib/orbe";

const SITE_URL = "https://orbefab.com/";

const JSON_LD = {
  "@context": "https://schema.org",
  "@graph": [
    {
      "@type": "Organization",
      name: "Orbefab",
      url: SITE_URL,
      logo: "https://orbefab.com/logo.png",
    },
    {
      "@type": "WebSite",
      name: "Orbefab",
      url: SITE_URL,
    },
    {
      "@type": "SoftwareApplication",
      name: "orbe",
      description: ABOUT,
      applicationCategory: "DeveloperApplication",
      operatingSystem: "Linux, macOS",
      offers: { "@type": "Offer", price: 0, priceCurrency: "USD" },
      url: "https://orbefab.com/orbe/",
      installUrl: "https://orbefab.com/orbe/",
      sameAs: GITHUB,
      license: [`${GITHUB}/blob/main/LICENSE-MIT`, `${GITHUB}/blob/main/LICENSE-APACHE`],
    },
  ],
};

export const Route = createFileRoute("/")({
  component: Home,
  head: () => ({
    meta: [
      { title: SEARCH.title },
      { name: "description", content: SEARCH.description },
      { property: "og:url", content: SITE_URL },
      { property: "og:title", content: SEARCH.title },
      { property: "og:description", content: SEARCH.description },
      { property: "og:image", content: SEARCH.picture },
      { property: "og:image:width", content: "1200" },
      { property: "og:image:height", content: "630" },
      { property: "og:image:alt", content: SEARCH.pictureAlt },
      { name: "twitter:card", content: "summary_large_image" },
      { name: "twitter:image", content: SEARCH.picture },
      { name: "twitter:title", content: SEARCH.title },
      { name: "twitter:description", content: SEARCH.description },
    ],
    links: [
      { rel: "canonical", href: SITE_URL },
      {
        rel: "preload",
        href: "/fonts/SchibstedGrotesk-latin-wght.woff2",
        as: "font",
        type: "font/woff2",
        crossOrigin: "anonymous",
      },
    ],
    scripts: [
      {
        type: "application/ld+json",
        children: JSON.stringify(JSON_LD),
      },
    ],
  }),
});

/** Without JavaScript nothing picks a project, so every one shows. */
const NO_SCRIPT_CSS =
  "[data-projects]{height:auto!important}[data-project]{position:relative!important;height:640px;visibility:visible!important;opacity:1!important}";

function Home() {
  return (
    <>
      <noscript>
        <style>{NO_SCRIPT_CSS}</style>
      </noscript>
      <Hero />
      <Agents />
      <Conversation />
      <Projects />
      <StartProject />
      <Boards />
      <Closing />
    </>
  );
}
