// A Block's page and a part's page in Markdown, for an agent. The build writes each beside its page as
// index.md, a file like any other, so no Worker runs for it. The page's head and its Link header, in
// apps/site/_headers, name it.
import { agentMessage } from "@orbe/brand/message";
import { alsoNeeds, blockNote, boardName, wiresText } from "./blocks.ts";
import { ratingName, si } from "./format.ts";
import { bandsText, checkedLine, type Need, needs } from "./needs.ts";
import { at, ORIGIN } from "./paths.ts";
import type { BlockRecord, FileEntry, PartRecord, PartText, Sheet } from "./records.ts";

const link = (text: string, path: string) => `[${text.replaceAll("[", "\\[").replaceAll("]", "\\]")}](${path.startsWith("/") ? `${ORIGIN}${path}` : path})`;
const cell = (text: string) => text.replace(/\s+/g, " ").replaceAll("|", "\\|");
const table = (head: readonly string[], rows: readonly (readonly string[])[]) =>
  [head, head.map(() => "---"), ...rows.map((row) => row.map(cell))].map((row) => `| ${row.join(" | ")} |`).join("\n");
const page = (sections: readonly (string | undefined)[]) => `${sections.filter((section) => section !== undefined).join("\n\n")}\n`;

const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

/** The files a person reads first: the sketch, the scene and the tests. */
const isSource = ({ path }: FileEntry) => path === "scene.jsonc" || path === "README.md" || path.startsWith("tests/") || /^firmware\/.+\.(?:ino|c|cpp|h)$/.test(path);

export interface BlockFacts {
  readonly record: BlockRecord;
  /** What it takes to build. */
  readonly sheet: Sheet;
  readonly wires: number;
  /** The title of a part, by its id. */
  readonly title: (id: string) => string;
  /** The build shows install lines. */
  readonly install: boolean;
}

const where = ({ value, shops, search }: Need) =>
  search === undefined
    ? shops
        .map(({ seller, url, note, opens }) => `${link(seller, url)}${note === undefined ? "" : `, ${note}`}${opens === undefined ? "" : `, which opens at ${opens}, so pick ${value}`}`)
        .join(" or ")
    : `Search for ${search}`;

export function blockMarkdown({ record, sheet, wires, title, install }: BlockFacts): string {
  const { project } = blockNote(record.name);
  const message = agentMessage("", project.text, record.name);
  return page([
    `# ${record.title}`,
    record.description,
    `${boardName(record.board, title(record.board)).long}, ${wiresText(wires)}. ${link("Play it in a browser", at.block(record.name))}.`,
    install
      ? `## Make it yours\n\nThis message starts from the Block. Put your own project in its first line.\n\n\`\`\`text\n${message.before}${message.idea}${message.after}\n\`\`\`\n\nOr add it yourself, in an empty folder: \`orbe add ${record.name}\``
      : undefined,
    `## What you need\n\n${table(
      ["How many", "What", "Names in the scene", "Where to buy"],
      needs(sheet, record.board).map((need) => [
        String(need.count),
        `${need.part === null ? capital(need.name) : link(title(need.part), at.part(need.part))}${need.value === undefined ? "" : `, ${need.value}`}${bandsText(need.bands) === "" ? "" : `, ${bandsText(need.bands)}`}${need.part === null ? `. ${need.detail}` : ""}`,
        need.refs.map((ref) => `\`${ref}\``).join(", "),
        where(need),
      ]),
    )}`,
    alsoNeeds(record.name) ?? undefined,
    checkedLine(sheet) ?? undefined,
    `## Files\n\n${record.files
      .filter(isSource)
      .map((file) => `- ${link(file.path, at.file(file.sha256))}`)
      .join("\n")}`,
    `License: ${record.license}`,
  ]);
}

export interface PartFacts {
  readonly record: PartRecord;
  /** Its params and ratings in the words `orbe part` prints. */
  readonly described: PartText;
  readonly install: boolean;
}

export function partMarkdown({ record, described, install }: PartFacts): string {
  const holes = new Set(record.holes?.strips.flat());
  const pins = record.pins.filter((pin) => !holes.has(pin.name)).map((pin) => `\`${pin.name}\``);
  const list = (heading: string, lines: readonly string[]) => (lines.length === 0 ? undefined : `## ${heading}\n\n${lines.map((line) => `- ${line}`).join("\n")}`);
  return page([
    `# ${record.title}`,
    record.description,
    `Id: \`${record.name}\`. ${link("See it in 3D", at.part(record.name))}.`,
    install ? `\`orbe part ${record.name}\` prints its card, and \`orbe add ${record.name}\` adds it to a project.` : undefined,
    pins.length === 0 ? undefined : `## Pins\n\n${pins.join(", ")}`,
    list("Settings", record.params.map((param, index) => `\`${param.name}\`: ${described.params[index] ?? ""}`)),
    list(
      "Ratings",
      record.ratings.map((rating, index) => `${ratingName(rating.name)}: ${rating.value === null ? "unrated" : si(rating.value, rating.unit)}${described.ratings[index] ?? ""}`),
    ),
    list("Not simulated", record.notSimulated.map(({ what, why }) => `${what}: ${why}`)),
    list("Docs", (record.docs ?? []).map(({ name, url }) => (url === undefined ? name : link(name, url)))),
    list("Where to buy", (record.buy ?? []).map(({ seller, url, checked }) => `${link(seller, url)}, checked ${checked}`)),
  ]);
}
