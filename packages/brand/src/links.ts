/** The menu and the footer of every page on orbefab.com. The home page and orbe's own pages are two
 * builds, so each link loads a whole page. */

export const GITHUB = "https://github.com/orbefab/orbe";
export const DOCS = "/orbe/";
export const BLOCKS = "/orbe/blocks/";
export const PARTS = "/orbe/parts/";

export const LIMITS = {
  title: "What orbe does not simulate yet",
  href: `${GITHUB}/blob/main/docs/limits.md`,
};

export const MENU = [
  { label: "Blocks", href: BLOCKS },
  { label: "Parts", href: PARTS },
  { label: "Docs", href: DOCS },
];

export const FOOTER = [
  {
    name: "orbe",
    links: [
      ...MENU,
      { label: LIMITS.title, href: LIMITS.href },
      { label: "Releases", href: `${GITHUB}/releases` },
      { label: "GitHub", href: GITHUB },
    ],
  },
  {
    name: "Orbefab",
    links: [
      { label: "Home", href: "/" },
      { label: "Brand", href: "/brand" },
      { label: "License", href: `${GITHUB}/blob/main/LICENSE-MIT` },
    ],
  },
];
