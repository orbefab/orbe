// What each page renders, read from the catalog the build gave the server side. Only the server
// functions in data.ts call these, so none of it reaches the browser.
import data from "virtual:orbe-site";
import { type BlockCircuit, type PartUse, readCatalogUse, whereLine } from "./circuit";
import { at } from "./paths";
import { readmeParagraphs } from "./readme";
import { type BlockRecord, dependencyId, type Item, type PartRecord } from "./records";
import type { Searchable } from "./search";
import { type PartSection, sectionOfPart } from "./sections";
import { STARTER } from "./starter";

/** A link to an item's page, with its title. */
export interface Linked {
  readonly title: string;
  readonly href: string;
}

export interface BlockCard {
  readonly name: string;
  readonly title: string;
  readonly description?: string;
  /** The board's title, the same name the Block page uses. */
  readonly board: string;
  /** How many parts the scene places. The Block page's list is this long. */
  readonly parts: number;
  /** The Block's picture, drawn ahead of time from its scene as it runs, or null when it has none. */
  readonly picture: string | null;
  /** Its speed on the CI runner when below real time, or null. */
  readonly speed: number | null;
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

const card = ({ record }: Item<BlockRecord>): BlockCard => {
  const circuit = circuitOf(record.name);
  return {
    name: record.name,
    title: record.title,
    description: record.description,
    board: circuit.board.title,
    parts: circuit.placed.length,
    picture: blockPictures.has(record.name) ? at.blockPicture(record.name) : null,
    speed: data.speeds[record.name] ?? null,
  };
};

const dependencyIds = (record: PartRecord | BlockRecord) => record.registryDependencies.map(dependencyId);

export const blockCards = () => data.blocks.map(card);

export const home = () => {
  const block = data.blocks.find((entry) => entry.record.name === STARTER);
  const sceneFile = block?.record.files.find((file) => file.path === "scene.jsonc");
  const scene = sceneFile === undefined ? undefined : data.texts[sceneFile.sha256];
  if (scene === undefined) throw new Error(`${STARTER} has no scene.jsonc`);
  return {
    blocks: blockCards().length,
    picture: blockPictures.has(STARTER) ? at.blockPicture(STARTER) : null,
    hold: circuitOf(STARTER).hold,
    parts: data.parts.filter((item) => item.listed !== false).length,
    scene,
  };
};

const pictures = new Set(data.pictures.parts);

/** The wire card: each wire kind's allowance for the edge check. */
export const wires = () => data.wires;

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

/** What the embed route draws: the player, and nothing else. */
export function blockPlayer(id: string) {
  const item = data.blocks.find((entry) => entry.record.name === id);
  if (item === undefined) return null;
  return {
    name: item.record.name,
    title: item.record.title,
    description: item.record.description,
    hold: circuitOf(id).hold,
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
  return {
    item,
    links: linked(names),
    circuit,
    readme: readmeParagraphs(readmeText, __ORBE_SITE_INSTALL__),
    speed: data.speeds[id] ?? null,
  };
}
