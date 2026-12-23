// A Block's README, as the page shows it: paragraphs, inline code, links and fenced code blocks.
// The leading title repeats the page's, so it is left out. The install paragraph says
// `orbe add`, which the site shows only when install lines are on.

export type ReadmeRun =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "code"; readonly text: string }
  | { readonly kind: "link"; readonly text: string; readonly href: string }
  | { readonly kind: "fence"; readonly text: string };

const INLINE = /\[([^\]]+)\]\(([^)]+)\)|`([^`]+)`/g;
/** A fenced code block: its opening line, which may name a language, its lines, and its close. */
const FENCE = /^```[^\n]*\n([\s\S]*?)\n```[ \t]*$/gm;

function runs(text: string): readonly ReadmeRun[] {
  const out: ReadmeRun[] = [];
  let cursor = 0;
  for (const match of text.matchAll(INLINE)) {
    const index = match.index ?? 0;
    if (index > cursor) out.push({ kind: "text", text: text.slice(cursor, index) });
    if (match[3] !== undefined) out.push({ kind: "code", text: match[3] });
    else out.push({ kind: "link", text: match[1] ?? "", href: match[2] ?? "" });
    cursor = index + match[0].length;
  }
  if (cursor < text.length) out.push({ kind: "text", text: text.slice(cursor) });
  return out;
}

/** The paragraphs the page shows, each fenced code block one `fence` run on its own. The line that
 * rebuilds the sketch is the same in every README and is for whoever changes it, so the page leaves it
 * to the file. `showInstall` keeps a paragraph or block that says `orbe add`. */
export function readmeParagraphs(markdown: string, showInstall: boolean): readonly (readonly ReadmeRun[])[] {
  const shown = (text: string) => text !== "" && !text.includes("arduino-cli compile") && (showInstall || !text.includes("orbe add"));
  const prose = (text: string) =>
    text
      .split(/\n\s*\n/)
      .map((paragraph) => paragraph.trim())
      .filter(shown)
      .map(runs);
  const body = markdown.replace(/^# [^\n]*\n*/, "");
  const out: (readonly ReadmeRun[])[] = [];
  let cursor = 0;
  for (const match of body.matchAll(FENCE)) {
    const index = match.index ?? 0;
    out.push(...prose(body.slice(cursor, index)));
    const text = match[1] ?? "";
    if (shown(text.trim())) out.push([{ kind: "fence", text }]);
    cursor = index + match[0].length;
  }
  out.push(...prose(body.slice(cursor)));
  return out;
}
