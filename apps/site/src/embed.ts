import { at, ORIGIN } from "./paths";

const attribute = (text: string) => text.replaceAll("&", "&amp;").replaceAll('"', "&quot;").replaceAll("<", "&lt;");

/** The one line of HTML that puts a Block's circuit on any page. */
export const embedLine = (id: string, title: string) =>
  `<iframe src="${ORIGIN}${at.blockEmbed(id)}" title="${attribute(title)}, a live circuit" width="100%" height="420" loading="lazy" allow="fullscreen" style="border:0;border-radius:12px"></iframe>`;
