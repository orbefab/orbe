import { describe, expect, it } from "vitest";
import { breadcrumbJsonLd, head, softwareApplicationJsonLd } from "./head.ts";
import { DOCS_DESCRIPTION, WHAT_IT_IS } from "./llms.ts";
import { at } from "./paths.ts";

describe("head", () => {
  it("adds robots noindex only when requested", () => {
    const listed = head({ title: "5 mm LED", description: "LED", path: at.part("led-5mm") });
    expect(listed.meta).not.toContainEqual({ name: "robots", content: "noindex" });

    const unlisted = head({ title: "0603 LED", description: "SMD LED", path: at.part("led-0603"), noindex: true });
    expect(unlisted.meta).toContainEqual({ name: "robots", content: "noindex" });
  });

  it("names the picture a link to a Block shows, and Orbefab's mark for the others", () => {
    const block = head({ title: "Button and LED on a Nano", description: "A button.", path: at.block("nano-button-led"), picture: { path: at.blockLink("nano-button-led"), alt: "The circuit." } });
    expect(block.meta).toContainEqual({ property: "og:image", content: "https://orbefab.com/orbe/blocks/nano-button-led/link.jpg" });
    expect(block.meta).toContainEqual({ name: "twitter:card", content: "summary_large_image" });
    expect(block.meta).toContainEqual({ property: "og:image:width", content: "1200" });
    const parts = head({ title: "Parts", description: "Parts.", path: at.parts });
    expect(parts.meta).toContainEqual({ property: "og:image", content: "https://orbefab.com/orbe/logo.png" });
    expect(parts.meta).toContainEqual({ name: "twitter:card", content: "summary" });
  });

  it("names the page in Markdown only where the build writes one", () => {
    const alternate = { rel: "alternate", type: "text/markdown", href: "/orbe/parts/led-5mm/index.md" };
    expect(head({ title: "LED", description: "LED", path: at.part("led-5mm"), markdown: true }).links).toContainEqual(alternate);
    expect(head({ title: "Parts", description: "Parts", path: at.parts }).links).toHaveLength(1);
  });

  it("emits SoftwareApplication JSON-LD for /orbe/", () => {
    const jsonLd = softwareApplicationJsonLd(WHAT_IT_IS);
    const page = head({ title: "Docs", description: DOCS_DESCRIPTION, path: at.home, jsonLd });
    expect(page.scripts).toHaveLength(1);
    expect(page.scripts[0]?.type).toBe("application/ld+json");
    expect(JSON.parse(page.scripts[0]?.children ?? "")).toEqual(jsonLd);
    expect(jsonLd).toEqual({
      "@context": "https://schema.org",
      "@type": "SoftwareApplication",
      name: "orbe",
      description: WHAT_IT_IS,
      applicationCategory: "DeveloperApplication",
      operatingSystem: "Linux x86_64, Linux arm64, macOS arm64",
      offers: {
        "@type": "Offer",
        price: 0,
        priceCurrency: "USD",
      },
      url: "https://orbefab.com/orbe/",
      license: [
        "https://github.com/orbefab/orbe/blob/main/LICENSE-MIT",
        "https://github.com/orbefab/orbe/blob/main/LICENSE-APACHE",
      ],
    });
  });

  it("emits BreadcrumbList JSON-LD for Block and part pages", () => {
    expect(breadcrumbJsonLd("Blocks", "Button and LED on a Nano", at.block("nano-button-led"))).toEqual({
      "@context": "https://schema.org",
      "@type": "BreadcrumbList",
      itemListElement: [
        { "@type": "ListItem", position: 1, name: "orbe", item: "https://orbefab.com/orbe/" },
        { "@type": "ListItem", position: 2, name: "Blocks", item: "https://orbefab.com/orbe/blocks/" },
        { "@type": "ListItem", position: 3, name: "Button and LED on a Nano", item: "https://orbefab.com/orbe/blocks/nano-button-led/" },
      ],
    });

    expect(breadcrumbJsonLd("Parts", "5 mm LED", at.part("led-5mm"))).toEqual({
      "@context": "https://schema.org",
      "@type": "BreadcrumbList",
      itemListElement: [
        { "@type": "ListItem", position: 1, name: "orbe", item: "https://orbefab.com/orbe/" },
        { "@type": "ListItem", position: 2, name: "Parts", item: "https://orbefab.com/orbe/parts/" },
        { "@type": "ListItem", position: 3, name: "5 mm LED", item: "https://orbefab.com/orbe/parts/led-5mm/" },
      ],
    });
  });
});
