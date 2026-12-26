import { describe, expect, it } from "vitest";
import { breadcrumbJsonLd, head } from "./head.ts";
import { at } from "./paths.ts";

describe("head", () => {
  it("names the page in Markdown only where the build writes one", () => {
    const alternate = { rel: "alternate", type: "text/markdown", href: "/orbe/parts/led-5mm/index.md" };
    expect(head({ title: "LED", description: "LED", path: at.part("led-5mm"), markdown: true }).links).toContainEqual(alternate);
    expect(head({ title: "Parts", description: "Parts", path: at.parts }).links).toHaveLength(1);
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
