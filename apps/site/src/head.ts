import { at, BASE, ORIGIN } from "./paths";

export type JsonLdPrimitive = string | number | boolean | null;
export type JsonLdValue = JsonLdPrimitive | JsonLdObject | readonly JsonLdValue[];
export type JsonLdObject = { readonly [key: string]: JsonLdValue };

type HeadMeta = { title: string } | { name: string; content: string } | { property: string; content: string };

export interface HeadOptions {
  readonly title: string;
  readonly description: string;
  readonly path: string;
  readonly noindex?: boolean;
  /** The 1200 x 630 picture an app shows for a link to the page, and what is on it. A page without
   * one shows Orbefab's mark. */
  readonly picture?: { readonly path: string; readonly alt: string };
  readonly jsonLd?: JsonLdObject;
  /** The page has an index.md beside it. */
  readonly markdown?: boolean;
}

/** JSON string safe to inline inside an HTML <script type="application/ld+json"> element. */
function serializeJsonLd(value: JsonLdObject): string {
  return JSON.stringify(value)
    .replaceAll("<", "\\u003c")
    .replaceAll(">", "\\u003e")
    .replaceAll("&", "\\u0026")
    .replaceAll("\u2028", "\\u2028")
    .replaceAll("\u2029", "\\u2029");
}

/** SoftwareApplication JSON-LD for the /orbe/ hub. */
export function softwareApplicationJsonLd(description: string): JsonLdObject {
  return {
    "@context": "https://schema.org",
    "@type": "SoftwareApplication",
    name: "orbe",
    description,
    applicationCategory: "DeveloperApplication",
    operatingSystem: "Linux x86_64, Linux arm64, macOS arm64",
    offers: {
      "@type": "Offer",
      price: 0,
      priceCurrency: "USD",
    },
    url: `${ORIGIN}${at.home}`,
    license: [
      "https://github.com/orbefab/orbe/blob/main/LICENSE-MIT",
      "https://github.com/orbefab/orbe/blob/main/LICENSE-APACHE",
    ],
  };
}

/** BreadcrumbList JSON-LD for a Block or part page: orbe > Blocks|Parts > item. */
export function breadcrumbJsonLd(section: "Blocks" | "Parts", itemName: string, itemPath: string): JsonLdObject {
  const sectionPath = section === "Blocks" ? at.blocks : at.parts;
  return {
    "@context": "https://schema.org",
    "@type": "BreadcrumbList",
    itemListElement: [
      { "@type": "ListItem", position: 1, name: "orbe", item: `${ORIGIN}${at.home}` },
      { "@type": "ListItem", position: 2, name: section, item: `${ORIGIN}${sectionPath}` },
      { "@type": "ListItem", position: 3, name: itemName, item: `${ORIGIN}${itemPath}` },
    ],
  };
}

/** A page's title, description, robots directive, structured data and address, as its head shows them. */
export function head({ title, description, path, noindex, picture, jsonLd, markdown }: HeadOptions) {
  const full = `${title} | Orbefab`;
  const url = `${ORIGIN}${path}`;
  const meta: HeadMeta[] = [
    { title: full },
    { name: "description", content: description },
    { property: "og:title", content: full },
    { property: "og:description", content: description },
    { property: "og:url", content: url },
    { property: "og:image", content: `${ORIGIN}${picture?.path ?? at.asset("logo.png")}` },
    { name: "twitter:card", content: picture === undefined ? "summary" : "summary_large_image" },
    { name: "twitter:title", content: full },
    { name: "twitter:description", content: description },
    { name: "twitter:image", content: `${ORIGIN}${picture?.path ?? at.asset("logo.png")}` },
  ];
  if (picture !== undefined)
    meta.push(
      { property: "og:image:width", content: "1200" },
      { property: "og:image:height", content: "630" },
      { property: "og:image:alt", content: picture.alt },
      { name: "twitter:image:alt", content: picture.alt },
    );
  if (noindex) meta.push({ name: "robots", content: "noindex" });
  return {
    meta,
    links: path.startsWith(BASE) && path.endsWith("/") ? [{ rel: "canonical", href: url }, ...(markdown ? [{ rel: "alternate", type: "text/markdown", href: `${path}index.md` }] : [])] : [],
    scripts: jsonLd === undefined ? [] : [{ type: "application/ld+json", children: serializeJsonLd(jsonLd) }],
  };
}
