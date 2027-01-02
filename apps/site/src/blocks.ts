// What the Blocks page and a Block's page say beyond a Block's own record: its group, and a project
// that starts from it. Keeping them here avoids adding keys to blocks/*/block.jsonc, which would bump
// the Block format. A new Block takes one line.
import { answer, forms, rank, type Searchable, wordsOf } from "./search.ts";

/** `short` is its name in the list of kinds. A search for a word in `words` finds the whole group. A word
 * for one thing in it, such as "knobs", is not there, so it finds the Blocks with that thing. */
export const BLOCK_GROUPS = [
  { id: "lights", name: "Lights", short: "Lights", words: ["lights"] },
  { id: "controls", name: "Buttons, knobs and keys", short: "Buttons", words: ["controls"] },
  { id: "sensors", name: "Sensors", short: "Sensors", words: ["sensors"] },
  { id: "screens", name: "Screens", short: "Screens", words: ["screens", "displays"] },
  { id: "motors", name: "Motors, sound and power", short: "Motors", words: ["motors"] },
  { id: "wifi", name: "Wi-Fi", short: "Wi-Fi", words: ["wifi", "wi-fi", "internet"] },
] as const;

export type BlockGroupId = (typeof BLOCK_GROUPS)[number]["id"];

/** The Blocks to start with, over the groups. */
export const CHOSEN_BLOCKS = ["nano-button-led", "nano-max7219-scroll", "devkitc-wifi-ntp-clock", "knob-dial"] as const;

/** Something to build at home that starts from a Block. */
export interface Project {
  /** On its button. */
  readonly name: string;
  /** What follows "I want to build". */
  readonly text: string;
  /** The listed part whose picture its button shows, one the project adds or turns on. */
  readonly part: string;
}

export interface BlockNote {
  readonly group: BlockGroupId;
  readonly project: Project;
}

const note = (group: BlockGroupId, name: string, text: string, part: string): BlockNote => ({ group, project: { name, text, part } });

// The same Block on another board shares its line.
const buttonLed = note("controls", "Doorbell", "a doorbell with a buzzer", "buzzer-12mm");
const encoder = note("controls", "Kitchen timer", "a kitchen timer that I set with the knob", "oled-ssd1306-128x64");
const ds18b20 = note("sensors", "Freezer alarm", "an alarm for when my freezer gets too warm", "buzzer-12mm");
const oledSh1106 = note("screens", "Reaction game", "a game that times how fast I press a button", "tactile-switch-6mm");
const mqttRelay = note("wifi", "Phone switch", "a lamp that I switch on from my phone", "relay-module-1ch");
const st7789 = note("screens", "Snake", "a Snake game that I steer with a joystick", "joystick-ky023");

/** Every Block, in the order its group shows it. */
export const BLOCK_NOTES: Readonly<Record<string, BlockNote>> = {
  "nano-led-fade": note("lights", "Bedside light", "a bedside light that fades out as I fall asleep", "led-5mm-yellow"),
  "nano-rgb-led": note("lights", "Mood light", "a mood light with a knob for the color", "potentiometer-wh148"),
  "nano-remote-lamp": note("lights", "TV backlight", "a strip light behind my TV that I control with the remote", "neopixel-stick-8"),
  "nano-neopixel-stick": note("lights", "Brushing timer", "a light bar that times two minutes of brushing teeth", "tactile-switch-6mm"),
  "nano-neopixel-ring": note("lights", "Dimmable lamp", "a round lamp that I dim with a knob", "ky-040"),
  "nano-shift-leds": note("lights", "Stop the light", "a game where I stop the running light with a button", "tactile-switch-6mm"),

  "nano-button-led": buttonLed,
  "uno-button-led": buttonLed,
  "devkitc-button-led": buttonLed,
  "esp32-button-led": buttonLed,
  "nano-joystick": note("controls", "Cat toy", "a cat toy that I steer with the joystick", "servo-sg90"),
  "nano-rotary-encoder": encoder,
  "devkitc-rotary-encoder": encoder,
  "nano-keypad": note("controls", "Secret box", "a box that opens with my secret code", "servo-sg90"),

  "nano-tmp36": note("sensors", "Color thermometer", "a night light that shows the room’s temperature as a color", "led-5mm-rgb-cc"),
  "nano-sd-logger": note("sensors", "Attic log", "a box that writes down how warm my attic gets all week", "battery-aa-4x"),
  "nano-ultrasonic": note("sensors", "Parking helper", "a parking helper that beeps when I get close to the wall", "buzzer-12mm"),
  "nano-pir": note("sensors", "Hallway light", "a hallway light that turns on when I walk by", "neopixel-stick-8"),
  "promini-cupboard-light": note("sensors", "Stair light", "a stair light on batteries that turns on when I walk by", "ldr-5mm"),
  "nano-mpu6050": note("sensors", "Level", "a level that shows when my shelf is straight", "oled-ssd1306-128x64"),
  "nano-treasure-finder": note("sensors", "Bike speedometer", "a speedometer for my bike with GPS", "oled-ssd1306-128x64"),
  "nano-ds18b20": ds18b20,
  "devkitc-ds18b20": ds18b20,
  "n16r8-rgb-thermometer": note("sensors", "Bath light", "a light that turns green when the bath water is right", "ds18b20"),
  "nano-thermistor": note("sensors", "Cabinet fan", "a fan that starts when my cabinet gets warm", "dc-motor-rf300fa"),
  "nano-plant-monitor": note("sensors", "Self-watering pot", "a plant pot that waters itself with a small pump", "relay-module-1ch"),
  "nano-water-alarm": note("sensors", "Tank filler", "a water tank that fills itself with a small pump", "relay-module-1ch"),
  "nano-light-comparator": note("sensors", "Night light", "a night light that turns on in the dark", "led-5mm-white"),
  "esp32-ldr-led": note("sensors", "Stair light", "a stair light that turns on in the dark when I walk by", "hc-sr501"),
  "devkitc-gy-bmp280": note("sensors", "Barometer", "a barometer that tells me when the weather is about to change", "oled-ssd1306-128x64"),
  "devkitc-bme280": note("sensors", "Fresh air", "a small screen that tells me when to air the room", "oled-sh1106-128x64"),
  "nano-kitchen-scale": note("sensors", "Pet feeder", "a pet feeder that weighs out each meal", "servo-sg90"),

  "nano-oled": note("screens", "Thermometer", "a room thermometer with this screen", "ds18b20"),
  "esp32-bmp280-oled": note("screens", "Weather display", "a small screen with the temperature indoors and outdoors", "ds18b20"),
  "nano-oled-sh1106": oledSh1106,
  "devkitc-oled-sh1106": oledSh1106,
  "nano-lcd1602-i2c": note("screens", "Scoreboard", "a scoreboard for game night with two buttons", "tactile-switch-6mm"),
  "nano-lcd1602": note("screens", "Stopwatch", "a stopwatch with a start and a stop button", "tactile-switch-6mm"),
  "nano-lcd-st7789": st7789,
  "devkitc-lcd-st7789": st7789,
  "nano-7seg-count": note("screens", "Dice", "an electronic dice with a button", "tactile-switch-6mm"),
  "nano-max7219-matrix": note("screens", "Desk pet", "a desk pet that smiles when I come close", "hc-sr04"),
  "nano-max7219-scroll": note("screens", "Door sign", "a sign for my door that says if I am busy", "tactile-switch-6mm"),
  "knob-dial": note("screens", "Tea timer", "a tea timer that I set by turning the dial", "jc3636k718"),

  "nano-servo-sweep": note("motors", "Needle thermometer", "a thermometer with a needle that moves", "tmp36"),
  "nano-dc-motor-mosfet": note("motors", "Desk fan", "a desk fan with a knob for the speed", "potentiometer-wh148"),
  "nano-l298n-gear-motor": note("motors", "Robot car", "a small rover that stops before a wall", "hc-sr04"),
  "nano-buzzer": note("motors", "Music box", "a music box that plays when I open the lid", "ldr-5mm"),
  "nano-relay-led": note("motors", "Bathroom fan", "a bathroom fan that turns itself off after ten minutes", "dc-motor-rf300fa"),
  "nano-plant-light": note("motors", "Fish feeder", "a feeder that feeds my fish at eight every morning", "servo-sg90"),
  "nano-aa-pack": note("motors", "Hands-free bin", "a bin with a lid that opens when my hand is near", "hc-sr04"),
  "nano-9v-regulator": note("motors", "Lantern", "a small lantern that runs on a battery", "led-5mm-white"),

  "devkitc-wifi-ntp-clock": note("wifi", "Desk clock", "a desk clock that shows the room temperature too", "ds18b20"),
  "devkitc-wifi-bmp280-poster": note("wifi", "Room sensor", "a room sensor that sends its readings to my home server", "gy-bmp280"),
  "xiao-mqtt-room-sensor": note("wifi", "Greenhouse sensor", "a small sensor that sends my greenhouse’s humidity to my phone", "gy-bme280"),
  "devkitc-wifi-mqtt-relay": mqttRelay,
  "esp32-wifi-mqtt-relay": mqttRelay,
  "esp32-wifi-bme280-sleep": note("wifi", "Garden sensor", "a weather sensor for my garden that runs on batteries", "gy-bme280"),
};

export function blockNote(id: string): BlockNote {
  const found = BLOCK_NOTES[id];
  if (found === undefined) throw new Error(`Block "${id}" has no line in BLOCK_NOTES, in apps/site/src/blocks.ts`);
  return found;
}

/** The same Block on every board it runs on, itself included, in the order of BLOCK_NOTES. */
export const sameBlock = (id: string): string[] => {
  const its = blockNote(id);
  return Object.keys(BLOCK_NOTES).filter((other) => BLOCK_NOTES[other] === its);
};

/** What people also look for a Block by that its title and tags do not say. */
const ALSO: Readonly<Record<string, readonly string[]>> = {
  "nano-led-fade": ["lamp"],
  "nano-button-led": ["switch"],
  "uno-button-led": ["switch"],
  "devkitc-button-led": ["switch"],
  "esp32-button-led": ["switch"],
  "nano-keypad": ["keys"],
  "nano-buzzer": ["sound", "music", "speaker", "beep", "alarm", "npn", "2n2222", "2n2222a", "p2n2222a"],
  "nano-dc-motor-mosfet": ["fan"],
  "nano-servo-sweep": ["robot"],
  "nano-sd-logger": ["data logger", "memory card", "sd"],
  "devkitc-wifi-ntp-clock": ["time"],
  "nano-light-comparator": ["light sensor", "dark", "night"],
  "esp32-ldr-led": ["light sensor", "dark", "night"],
  "promini-cupboard-light": ["lamp", "wardrobe", "door"],
  "nano-lcd-st7789": ["color"],
  "devkitc-lcd-st7789": ["color"],
  "knob-dial": ["touchscreen"],
  "devkitc-gy-bmp280": ["weather"],
  "esp32-wifi-bme280-sleep": ["weather"],
  "n16r8-rgb-thermometer": ["color", "light"],
};

export const alsoCalled = (id: string): readonly string[] => ALSO[id] ?? [];

/** What building a Block takes that orbe has no part for. It follows "You also need". */
const ALSO_TAKES: Readonly<Record<string, string>> = {
  "nano-9v-regulator": "a snap connector with wires for the battery, and a USB cable with a mini-B plug to load the sketch",
  "nano-aa-pack": "four AA cells for the holder",
  "promini-cupboard-light": "four AA cells for the holder, a 5 V USB serial adapter to load the sketch, and a soldering iron to put the pins on the Pro Mini",
  "nano-dc-motor-mosfet": "four AA cells for the holder, and a soldering iron to put the two wires on the motor",
  "nano-l298n-gear-motor": "four AA cells for the holder, and a soldering iron to put the two wires on the motor",
  "nano-neopixel-stick": "a soldering iron and a 3 pin header, to put a pin on the stick’s GND, 5V and DIN pads",
  "nano-neopixel-ring": "a soldering iron and a 3 pin header, to put a pin on the ring’s GND, 5V and DIN pads",
  "nano-lcd-st7789": "a soldering iron and an 8 pin header, to put pins on the display",
  "devkitc-lcd-st7789": "a soldering iron and an 8 pin header, to put pins on the display",
  "nano-lcd1602": "a soldering iron, to put on the pins that come with the display",
  "nano-keypad": "a soldering iron, to put on the pins that come with the keypad",
  "nano-mpu6050": "a soldering iron, to put on the pins that come with the sensor",
  "devkitc-bme280": "a soldering iron, to put on the pins that come with the sensor",
  "devkitc-gy-bmp280": "a soldering iron, to put on the pins that come with the sensor",
  "devkitc-wifi-bmp280-poster": "a soldering iron, to put on the pins that come with the sensor",
  "esp32-bmp280-oled": "a soldering iron, to put on the pins that come with the sensor",
  "esp32-wifi-bme280-sleep": "four AA cells for the holder, a soldering iron to put on the pins that come with the sensor, and a USB cable with a micro-B plug to load the sketch",
  "n16r8-rgb-thermometer": "a soldering iron, to join the two pads marked RGB unless yours are joined already",
  "xiao-mqtt-room-sensor": "a soldering iron, to put on the pins that come with the XIAO and with the sensor",
  "nano-kitchen-scale": "a soldering iron, to solder the load cell’s four wires to the HX711 board",
  "knob-dial": "a USB-C cable to load the sketch",
};

/** The line under a Block's list of what to buy, or null when the list has everything. */
export const alsoNeeds = (id: string): string | null => (ALSO_TAKES[id] === undefined ? null : `You also need ${ALSO_TAKES[id]}.`);

export const blockGroupName = (id: BlockGroupId): string => BLOCK_GROUPS.find((group) => group.id === id)?.name ?? "";

/** The boards the switch over the Blocks offers. */
export const BOARD_KINDS = [
  { id: "arduino", name: "Arduino" },
  { id: "esp32", name: "ESP32" },
  { id: "esp32-s3", name: "ESP32-S3" },
] as const;

export type BoardKind = (typeof BOARD_KINDS)[number]["id"];

export interface BoardName {
  /** On a card. */
  readonly short: string;
  /** In a line of its own. */
  readonly long: string;
  readonly kind?: BoardKind;
  /** It is a finished device, so a Block made for it runs on no other board. */
  readonly device?: true;
}

/** A board by the name people use. */
const BOARDS: Readonly<Record<string, BoardName>> = {
  "nano-board": { short: "Nano", long: "Arduino Nano", kind: "arduino" },
  "pro-mini-board": { short: "Pro Mini", long: "Arduino Pro Mini", kind: "arduino" },
  "uno-board": { short: "Uno", long: "Arduino Uno", kind: "arduino" },
  "esp32-devkitc-v4": { short: "ESP32", long: "ESP32 board", kind: "esp32" },
  "esp32s3-devkitc-1": { short: "ESP32-S3", long: "ESP32-S3 board", kind: "esp32-s3" },
  "esp32s3-n16r8-board": { short: "ESP32-S3", long: "ESP32-S3 N16R8 board", kind: "esp32-s3" },
  "xiao-esp32s3": { short: "XIAO", long: "XIAO ESP32S3", kind: "esp32-s3" },
  jc3636k718: { short: "ESP32-S3", long: "ESP32-S3 device", kind: "esp32-s3", device: true },
};

export const boardName = (id: string, title: string): BoardName => BOARDS[id] ?? { short: title, long: title };

/** A Block on one of its boards, which has a page of its own. The search reads its words. */
export interface BlockOn extends Searchable {
  readonly href: string;
  /** The board as its card says it, such as "Nano". */
  readonly board: string;
  readonly kind?: BoardKind;
  readonly device?: true;
  readonly wires: number;
  /** The Block's picture, drawn ahead of time from its scene as it runs, or null when it has none. */
  readonly picture: string | null;
  /** The same one, small, for a row of the list. */
  readonly small: string | null;
}

/** One card of the list: a Block, on each of its boards. */
export interface BlockCard {
  readonly group: BlockGroupId;
  readonly on: readonly [BlockOn, ...BlockOn[]];
}

/** Where a card leads, and what it says. */
export interface ShownCard extends BlockOn {
  readonly group: BlockGroupId;
  /** The kinds of board it runs on. */
  readonly kinds: readonly (BoardKind | undefined)[];
  /** Its boards, and its wires when every board takes the same number. */
  readonly facts: readonly string[];
}

/** The words a search finds a Block by past its own: its board's and its parts'. What nearly every
 * circuit has, such as a breadboard, gives its name and number but not its tags, which say nothing about
 * one Block. */
export const partWords = (board: BoardName, parts: readonly (Searchable & { readonly plumbing: boolean })[]): string =>
  [...new Set([board.long, ...parts.flatMap(({ name, title, maker, number, categories, plumbing }) => [name, title, maker, number, ...(plumbing ? [] : (categories ?? []))])])]
    .filter((word) => word !== null && word !== undefined)
    .join(", ");

/** How well `block` fits the words, 0 the best, or undefined when it does not. A name of the Block or one
 * of its tags that is just those words comes before one that has them among others. */
function fit(block: BlockOn, texts: readonly string[]): number | undefined {
  const ranks = texts.flatMap((text) => rank(block, text) ?? []);
  if (ranks.length === 0) return undefined;
  const best = Math.min(...ranks);
  const named = [block.title, ...(block.categories ?? [])].some((name) => texts.includes(name.toLowerCase()));
  return best === 0 ? 0 : named ? 1 : best + 1;
}

/** The cards in the list's order. A search puts the best first, and the group its words name before the
 * rest. With `board`, a card leads to its page on that board, and a Block without one is left out. */
export function findBlocks(cards: readonly BlockCard[], query = "", board: BoardKind | null = null, group: BlockGroupId | null = null): ShownCard[] {
  const texts = forms(query);
  const [words] = texts;
  const named = BLOCK_GROUPS.find((each) => (each.words as readonly string[]).includes(words ?? ""))?.id;
  const place = (card: BlockCard, block: BlockOn): number | undefined => {
    if (words === undefined) return 0;
    const at = fit(block, texts);
    if (card.group === named) return at ?? 4;
    return at === undefined ? undefined : at + (named === undefined ? 0 : 5);
  };
  return cards
    .filter((card) => group === null || card.group === group)
    .flatMap((card) => {
      const [best] = card.on
        .filter((block) => board === null || block.kind === board)
        .flatMap((block) => {
          const at = place(card, block);
          return at === undefined ? [] : [{ block, at }];
        })
        .sort((a, b) => a.at - b.at);
      if (best === undefined) return [];
      const boards = [...new Set(card.on.map((block) => block.board))];
      const same = new Set(card.on.map((block) => block.wires)).size === 1;
      return [{ at: best.at, shown: { ...best.block, group: card.group, kinds: card.on.map(({ kind }) => kind), facts: [...boards, ...(same ? [wiresText(best.block.wires)] : [])] } }];
    })
    .sort((a, b) => a.at - b.at)
    .map(({ shown }) => shown);
}

/** One letter too many, one missing or two swapped, after the first. A letter in place of another makes
 * a word of its own too often, as "solar" is not "sonar". */
function oneOff(a: string, b: string): boolean {
  let at = 0;
  while (at < a.length && a[at] === b[at]) at += 1;
  if (at === 0) return false;
  const [x, y] = [a.slice(at), b.slice(at)];
  return x.slice(1) === y || x === y.slice(1) || (x[0] === y[1] && x[1] === y[0] && x.slice(2) === y.slice(2));
}

/** Little words of a title. Nobody looks for one, so none is what a typo meant. */
const LITTLE: readonly string[] = ["over", "through", "with"];

/** The search a typo may have meant, such as "oled" for "oledd", when neither a Block nor a part fits it
 * as typed. The page offers it and does not run it by itself. */
export function nearest(cards: readonly BlockCard[], parts: readonly (Searchable & { readonly section: string })[], query: string): string | undefined {
  if (findBlocks(cards, query).length > 0 || answer(parts, query).length > 0) return undefined;
  const wordsIn = (items: readonly Searchable[]) =>
    items.flatMap(({ name, title, maker, number, description, categories }) => [title, ...(categories ?? []), name, maker ?? "", number ?? "", description ?? ""].flatMap(wordsOf));
  const ours = new Set(wordsIn(cards.flatMap((card) => card.on)));
  const known = new Set([...ours, ...wordsIn(parts)]);
  const [words = ""] = forms(query);
  const meant = words
    .split(" ")
    .map((word) => (/^[a-z]{5,}$/.test(word) && !known.has(word) ? [...ours].find((each) => each.length > 3 && !LITTLE.includes(each) && oneOff(word, each)) : undefined) ?? word)
    .join(" ");
  return meant !== words && findBlocks(cards, meant).length > 0 ? meant : undefined;
}

/** What to say of Blocks that run only on another board than the one asked for. Most circuits move to
 * another board. One that needs Wi-Fi or a device of its own does not. */
export function elsewhereLine(found: readonly ShownCard[], board: BoardKind): string {
  const one = found.length === 1;
  const others = BOARD_KINDS.filter(({ id }) => id !== board && found.some((card) => card.kinds.includes(id))).map(({ name }) => name);
  const there = `${one ? "There is one" : `There are ${found.length}`} for ${others.join(" and ")}`;
  const wifi = (card: ShownCard) => board === "arduino" && card.group === "wifi";
  if (found.every(wifi)) return `An Arduino Nano or Uno has no Wi-Fi. ${there}, which ${others.length === 1 ? "has" : "have"} it.`;
  if (found.every((card) => card.device === true)) return `${there}, on a device with everything built in.`;
  if (found.every((card) => wifi(card) || card.device === true)) return `${there}.`;
  return `${there}. Your agent can adapt ${one ? "it" : "one"} to your board.`;
}

/** The cards in their groups. */
export const groupBlocks = (cards: readonly ShownCard[]) =>
  BLOCK_GROUPS.map(({ id, name }) => ({ id, name, blocks: cards.filter((card) => card.group === id) })).filter((group) => group.blocks.length > 0);

/** A Block's title without its board, which its card and its page say beside it. */
export const shortTitle = (title: string): string => title.replace(/ (?:on|with) an? (?:Nano|Uno|DevKitC-1|ESP32-DevKitC)$/, "");

export const wiresText = (count: number): string => (count === 0 ? "no wires" : count === 1 ? "1 wire" : `${count} wires`);
