// What each page renders, read from the catalog the build gave the server side. Only the server
// functions in data.ts call these, so none of it reaches the browser.
import data from "virtual:orbe-site";
import { alsoCalled, alsoNeeds, type BlockCard, type BlockOn, blockNote, BLOCK_NOTES, boardName, partWords, sameBlock, shortTitle } from "./blocks";
import type { Scene } from "./components/stage";
import { type BlockCircuit, type PartUse, readCatalogUse, whereLine } from "./circuit";
import { at } from "./paths";
import { checkedLine, needs } from "./needs";
import { readmeParagraphs } from "./readme";
import { type BlockRecord, dependencyId, type Item, type PartRecord } from "./records";
import type { Searchable } from "./search";
import { isPlumbing, type PartSection, sectionOfPart } from "./sections";

/** A link to an item's page, with its title. */
export interface Linked {
  readonly title: string;
  readonly href: string;
}

/** A part as the parts list shows it and the search reads it. */
export interface Listed extends Searchable {
  readonly href: string;
  readonly section: PartSection;
  /** "in N Blocks", "on the …", or empty when neither applies. */
  readonly use: string;
  /** The part's picture, drawn ahead of time from its 3D model, or null when it has none. */
  readonly picture: string | null;
}

/** A part as the Blocks page offers it to a search no Block answers. Its summary is left out, since a word
 * there, such as "water-clear", does not make it a part for water. */
export type NamedPart = Omit<Listed, "description" | "use">;

let catalogUse: ReturnType<typeof readCatalogUse> | undefined;

/** One pass over the scenes. The card, the Block page and every part page read this. */
function catalog() {
  catalogUse ??= readCatalogUse(data.blocks, data.parts, data.texts, data.scenes);
  return catalogUse;
}

function circuitOf(name: string): BlockCircuit {
  const circuit = catalog().circuits[name];
  if (circuit === undefined) throw new Error(`${name} has no scene`);
  return circuit;
}

function useOf(name: string): PartUse {
  return catalog().uses[name] ?? { blocks: [], boards: [], parts: [] };
}

function linked(names: readonly string[]): Record<string, Linked> {
  const entry = (name: string): Linked => {
    const block = data.blocks.find((item) => item.record.name === name);
    if (block !== undefined) return { title: block.record.title, href: at.block(name) };
    return { title: data.parts.find((item) => item.record.name === name)?.record.title ?? name, href: at.part(name) };
  };
  return Object.fromEntries(names.map((name) => [name, entry(name)]));
}

const blockPictures = new Set(data.pictures.blocks);
const rowPictures = new Set(data.pictures.rows);

/** A Block's pictures of the live view, which its page and its embed show until the circuit is live. */
const sceneOf = (id: string): Scene | null => {
  const board = data.scenePictures[id];
  return board === undefined ? null : { dark: at.blockScenePicture(id, "dark"), light: at.blockScenePicture(id, "light"), board };
};

/** A Block on its board, with the words a search reads: its own, then its board's and its parts'. */
const blockOn = ({ record }: Item<BlockRecord>): BlockOn => {
  const { board, placed } = circuitOf(record.name);
  const its = data.parts.flatMap(({ record: part }) =>
    placed.some(({ id }) => id === part.name)
      ? [{ name: part.name, title: part.title, maker: part.real.maker, number: part.real.number, categories: part.categories, plumbing: isPlumbing(part.name) }]
      : [],
  );
  const name = boardName(board.id, board.title);
  return {
    name: record.name,
    title: shortTitle(record.title),
    categories: [...(record.categories ?? []), ...alsoCalled(record.name)],
    description: partWords(name, its),
    href: at.block(record.name),
    board: name.short,
    kind: name.kind,
    device: name.device,
    wires: data.wireCounts[record.name] ?? 0,
    picture: blockPictures.has(record.name) ? at.blockPicture(record.name) : null,
    small: rowPictures.has(record.name) ? at.blockSmallPicture(record.name) : null,
  };
};

/** The same Block on each board the catalog has it on, in the list's order. */
const onEachBoard = (id: string): BlockOn[] =>
  sameBlock(id).flatMap((name) => data.blocks.filter((item) => item.record.name === name).map(blockOn));

const dependencyIds = (record: PartRecord | BlockRecord) => record.registryDependencies.map(dependencyId);

/** One card for each Block, whatever number of boards it runs on, in the list's order. */
export const blockCards = (): BlockCard[] =>
  Object.keys(BLOCK_NOTES).flatMap((id) => {
    const [first, ...rest] = onEachBoard(id);
    return first?.name === id ? [{ group: blockNote(id).group, on: [first, ...rest] }] : [];
  });

const pictures = new Set(data.pictures.parts);

export const parts = (): Listed[] =>
  [...data.parts]
    .filter((item) => item.listed !== false)
    .sort((a, b) => a.record.title.localeCompare(b.record.title))
    .map(({ record }) => {
      const use = useOf(record.name);
      return {
        name: record.name,
        title: record.title,
        maker: record.real.maker,
        number: record.real.number,
        description: record.description,
        categories: record.categories,
        href: at.part(record.name),
        section: sectionOfPart(record.name),
        use: whereLine(use),
        picture: pictures.has(record.name) ? at.partPicture(record.name) : null,
      };
    });

export const namedParts = (): NamedPart[] => parts().map(({ description: _, use: __, ...named }) => named);

export function part(id: string) {
  const item = data.parts.find((entry) => entry.record.name === id);
  if (item === undefined) return null;
  const use = useOf(id);
  const names = [
    ...dependencyIds(item.record),
    ...use.blocks.map((block) => block.id),
    ...use.boards.map((board) => board.id),
    ...(use.parts ?? []).map((parent) => parent.id),
  ];
  const described = data.described[id];
  if (described === undefined) throw new Error(`${id} has no text from partText`);
  const card = data.cards[id];
  if (card === undefined) throw new Error(`${id} has no card values`);
  return { item, links: linked(names), use, where: whereLine(use), picture: pictures.has(id) ? at.partPicture(id) : null, shown: data.shown[id], described, card };
}

function packOf(id: string): string {
  const pack = data.packs[id];
  if (pack === undefined) throw new Error(`${id} has no pack`);
  return pack;
}

/** What the embed route draws: the picture, the circuit once it starts, and the name under it. */
export function blockPlayer(id: string) {
  const item = data.blocks.find((entry) => entry.record.name === id);
  if (item === undefined) return null;
  return {
    name: item.record.name,
    title: item.record.title,
    short: shortTitle(item.record.title),
    description: item.record.description,
    picture: blockPictures.has(id) ? at.blockPicture(id) : null,
    scene: sceneOf(id),
    pack: packOf(id),
  };
}

/** A Block's page: its scene's parts, the sketch, scene and test, and the README. The README's
 * install paragraph is kept only when install lines can show. */
export function block(id: string) {
  const item = data.blocks.find((entry) => entry.record.name === id);
  if (item === undefined) return null;
  const circuit = circuitOf(id);
  const readmeFile = item.record.files.find((file) => file.path === "README.md");
  const readmeText = readmeFile === undefined ? undefined : data.texts[readmeFile.sha256];
  if (readmeText === undefined) throw new Error(`${id} has no README.md`);
  const names = circuit.placed.map((placed) => placed.id);
  const { group, project } = blockNote(id);
  const sheet = data.sheets[id];
  if (sheet === undefined) throw new Error(`${id} has no parts list`);
  const picture = blockPictures.has(id) ? at.blockPicture(id) : null;
  return {
    item,
    links: linked(names),
    circuit,
    group,
    board: boardName(circuit.board.id, circuit.board.title).long,
    wires: data.wireCounts[id] ?? 0,
    /** The page of the same Block on each of its boards, this one included. */
    boards: onEachBoard(id).map(({ name, board, href }) => ({ name, board, href })),
    needs: needs(sheet, circuit.board.id).map((need) => ({ ...need, picture: need.part !== null && pictures.has(need.part) ? at.partPicture(need.part) : null })),
    also: alsoNeeds(id),
    /** When its shop links were last looked at. */
    checked: checkedLine(sheet),
    picture,
    scene: sceneOf(id),
    pack: packOf(id),
    /** The picture an app shows for a link to the page, or null when it has none. */
    link: data.pictures.links.includes(id) ? at.blockLink(id) : null,
    ideas: [
      { name: project.name, text: project.text, picture: at.partPicture(project.part) },
      { name: "As it is", text: "this circuit, just as it is", picture: picture ?? at.partPicture(project.part) },
    ] as const,
    readme: readmeParagraphs(readmeText, __ORBE_SITE_INSTALL__),
    speed: data.speeds[id] ?? null,
  };
}
