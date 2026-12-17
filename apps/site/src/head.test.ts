import { describe, expect, it } from "vitest";
import { breadcrumbJsonLd, head, softwareApplicationJsonLd } from "./head.ts";
import { HOME_DESCRIPTION } from "./llms.ts";
import { at } from "./paths.ts";

describe("head", () => {
  it("adds robots noindex only when requested", () => {
    const listed = head({ title: "5 mm LED", description: "LED", path: at.part("led-5mm") });
    expect(listed.meta).not.toContainEqual({ name: "robots", content: "noindex" });

    const unlisted = head({ title: "0603 LED", description: "SMD LED", path: at.part("led-0603"), noindex: true });
    expect(unlisted.meta).toContainEqual({ name: "robots", content: "noindex" });
  });

  it("emits SoftwareApplication JSON-LD for /orbe/", () => {
    const jsonLd = softwareApplicationJsonLd(HOME_DESCRIPTION);
    const page = head({ title: "Get orbe", description: HOME_DESCRIPTION, path: at.home, jsonLd });
    expect(page.scripts).toHaveLength(1);
    expect(page.scripts[0]?.type).toBe("application/ld+json");
    expect(JSON.parse(page.scripts[0]?.children ?? "")).toEqual(jsonLd);
    expect(jsonLd).toEqual({
      "@context": "https://schema.org",
      "@type": "SoftwareApplication",
      name: "orbe",
      description: HOME_DESCRIPTION,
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
