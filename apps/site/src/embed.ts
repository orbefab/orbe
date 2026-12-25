import { at, ORIGIN } from "./paths";

/** The heights the Embed box offers, in CSS pixels. */
export const HEIGHTS = [
  ["Small", 320],
  ["Medium", 420],
  ["Large", 560],
] as const;

export interface EmbedChoice {
  readonly height: number;
  /** Load the circuit with the frame, not on a press. */
  readonly now: boolean;
}

export const embedPath = (id: string, now: boolean) => `${at.blockEmbed(id)}${now ? "?start=now" : ""}`;

const attribute = (text: string) => text.replaceAll("&", "&amp;").replaceAll('"', "&quot;").replaceAll("<", "&lt;");

/** The one line that puts a Block's circuit on any page. */
export function embedLine(id: string, title: string, { height, now }: EmbedChoice): string {
  return `<iframe src="${ORIGIN}${embedPath(id, now)}" title="${attribute(title)}, a live circuit" width="100%" height="${height}" loading="lazy" style="border:0;border-radius:12px"></iframe>`;
}
