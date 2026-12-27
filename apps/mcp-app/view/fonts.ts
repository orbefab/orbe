// The viewer's two faces, from bytes in the page. A face made this way loads nothing, so it works in an
// app whose rules allow no font from a data URL.
import mono from "@orbe/brand/fonts/JetBrainsMono-latin-wght.woff2?inline";
import grotesk from "@orbe/brand/fonts/SchibstedGrotesk-latin-wght.woff2?inline";

const bytes = (url: string) => Uint8Array.from(atob(url.slice(url.indexOf(",") + 1)), (c) => c.charCodeAt(0));

for (const [name, url, weight] of [
  ["Schibsted Grotesk", grotesk, "400 900"],
  ["JetBrains Mono", mono, "100 800"],
] as const) {
  document.fonts.add(new FontFace(name, bytes(url), { weight }));
}
