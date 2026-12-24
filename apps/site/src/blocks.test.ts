import { agentMessage, INSTALL } from "@orbe/brand/message";
import { describe, expect, it } from "vitest";
import {
  alsoCalled,
  alsoNeeds,
  BLOCK_GROUPS,
  BLOCK_NOTES,
  type BlockCard,
  type BlockOn,
  blockNote,
  boardName,
  CHOSEN_BLOCKS,
  elsewhereLine,
  findBlocks,
  groupBlocks,
  nearest,
  partWords,
  sameBlock,
  shortTitle,
  wiresText,
} from "./blocks";
import { answer, type Searchable } from "./search";
import { isPlumbing, sectionOfPart } from "./sections";
import { repoItem, repoItems, repoSceneParts } from "./test-repo";

const on = (block: Partial<BlockOn>): BlockOn => ({ name: "b", title: "", href: "", board: "Nano", kind: "arduino", wires: 4, picture: null, small: null, ...block });

describe("the search on Blocks", () => {
  const cards: readonly BlockCard[] = [
    { group: "controls", on: [on({ name: "nano-button-led", title: "Button and LED", wires: 6 }), on({ name: "devkitc-button-led", title: "Button and RGB LED", board: "ESP32-S3", kind: "esp32-s3", wires: 3 })] },
    { group: "screens", on: [on({ name: "nano-oled", title: "Hello on an OLED", description: "OLED display module, screen" }), on({ name: "devkitc-oled", title: "Hello on an OLED", board: "ESP32-S3", kind: "esp32-s3" })] },
    { group: "screens", on: [on({ name: "knob-dial", title: "Dial", board: "ESP32-S3", kind: "esp32-s3", wires: 0 })] },
    { group: "sensors", on: [on({ name: "nano-pir", title: "Motion sensor", description: "Arduino Nano, 5 mm LED" })] },
  ];
  const names = (...asked: [string, ("arduino" | "esp32-s3" | null)?, ("controls" | "screens" | null)?]) => findBlocks(cards, ...asked).map((card) => card.name);

  it("shows one card for the Blocks that share a line, with each board on it", () => {
    expect(findBlocks(cards).map((card) => card.facts.join(", "))).toEqual(["Nano, ESP32-S3", "Nano, ESP32-S3, 4 wires", "ESP32-S3, no wires", "Nano, 4 wires"]);
    expect(sameBlock("uno-button-led")).toEqual(["nano-button-led", "uno-button-led", "devkitc-button-led", "esp32-button-led"]);
    expect(sameBlock("nano-pir")).toEqual(["nano-pir"]);
  });

  it("puts a Block named by the words before one that has such a part", () => {
    expect(names("led")).toEqual(["nano-button-led", "nano-oled", "nano-pir"]);
    expect(names("LEDs")).toEqual(["nano-button-led", "nano-oled", "nano-pir"]);
    expect(names("stepper")).toEqual([]);
  });

  it("finds a kind by its name", () => {
    expect(names("screens")).toEqual(["nano-oled", "knob-dial"]);
  });

  it("leads to the board that was picked, or the one the words name", () => {
    expect(names("", "esp32-s3")).toEqual(["devkitc-button-led", "devkitc-oled", "knob-dial"]);
    expect(names("", "arduino", "screens")).toEqual(["nano-oled"]);
    expect(names("rgb")).toEqual(["devkitc-button-led"]);
    expect(names("motion", "esp32-s3")).toEqual([]);
  });
});

describe("the search over every Block", () => {
  const partOf = (id: string) => {
    const { title, tags, real } = repoItem("parts", id);
    return { name: id, title, categories: tags, maker: real?.maker, number: real?.number } satisfies Searchable;
  };
  const parts = repoItems("parts").listed.map((id) => ({ ...partOf(id), section: sectionOfPart(id) }));
  const cards = Object.keys(BLOCK_NOTES)
    .filter((id) => sameBlock(id)[0] === id)
    .map((id): BlockCard => {
      const [first, ...rest] = sameBlock(id).map((name) => {
        const { title, tags = [], board = "" } = repoItem("blocks", name);
        const its = boardName(board, board);
        const words = partWords(its, repoSceneParts(name).map((part) => ({ ...partOf(part), plumbing: isPlumbing(part) })));
        return on({ name, title: shortTitle(title), categories: [...tags, ...alsoCalled(name)], description: words, board: its.short, kind: its.kind, device: its.device });
      });
      return { group: blockNote(id).group, on: [first as BlockOn, ...rest] };
    });
  const find = (words: string) => findBlocks(cards, words).map(({ name }) => name);

  it.each([
    ["thermometer", "nano-tmp36"],
    ["temperature sensor", "nano-tmp36"],
    ["oled", "nano-oled"],
    ["lcd", "nano-lcd1602-i2c"],
    ["led", "nano-led-fade"],
    ["servo", "nano-servo-sweep"],
    ["buttons", "nano-button-led"],
    ["sound", "nano-buzzer"],
    ["motion", "nano-pir"],
    ["wifi", "devkitc-wifi-ntp-clock"],
    // A board, by its name, its maker and its number.
    ["jc3636k718", "knob-dial"],
    ["guition", "knob-dial"],
    ["esp32s3-devkitc-1", "devkitc-button-led"],
    ["ESP32-S3-DevKitC-1", "devkitc-button-led"],
    ["espressif", "devkitc-button-led"],
    ["uno", "uno-button-led"],
    // A part, by its maker and its number.
    ["p2n2222a", "nano-buzzer"],
    ["irlz44n", "nano-dc-motor-mosfet"],
    ["GL5528", "nano-light-comparator"],
    ["B3F-1000", "nano-button-led"],
    ["mabuchi", "nano-dc-motor-mosfet"],
    ["breadboard", "nano-led-fade"],
    // One or several.
    ["battery", "nano-aa-pack"],
    ["batteries", "nano-aa-pack"],
    ["switch", "nano-button-led"],
    ["switches", "nano-button-led"],
    ["servos", "nano-servo-sweep"],
    ["relays", "nano-relay-led"],
    // One thing of a group with several.
    ["knob", "nano-rotary-encoder"],
    ["knobs", "nano-rotary-encoder"],
    ["keys", "nano-keypad"],
    ["key", "nano-keypad"],
    ["light sensor", "nano-light-comparator"],
    ["light sensors", "nano-light-comparator"],
    ["motor", "nano-dc-motor-mosfet"],
    ["motors", "nano-dc-motor-mosfet"],
    ["fan", "nano-dc-motor-mosfet"],
    ["robot", "nano-servo-sweep"],
    ["lamp", "nano-led-fade"],
    ["time", "devkitc-wifi-ntp-clock"],
    // A whole group.
    ["lights", "nano-led-fade"],
    ["screens", "nano-oled"],
    ["sensors", "nano-tmp36"],
    ["Wi-Fi", "devkitc-wifi-ntp-clock"],
  ])("puts first for %s: %s", (words, first) => {
    expect(find(words)[0]).toBe(first);
    expect(nearest(cards, parts, words)).toBeUndefined();
  });

  it("finds each Block with the thing, and all of a group", () => {
    expect(find("batteries").sort()).toEqual(["esp32-wifi-bme280-sleep", "nano-9v-regulator", "nano-aa-pack", "nano-dc-motor-mosfet"]);
    expect(find("knobs").slice(0, 2)).toEqual(["nano-rotary-encoder", "knob-dial"]);
    for (const id of ["nano-button-led", "nano-keypad", "nano-joystick", "nano-rotary-encoder"]) expect(find("switches")).toContain(id);
    for (const { id, words } of BLOCK_GROUPS) {
      const its = cards.filter(({ group }) => group === id).length;
      for (const word of words) expect(findBlocks(cards, word).slice(0, its).map(({ group }) => group), word).toEqual(Array(its).fill(id));
    }
  });

  it("finds every Block by each part in it, its maker and its number", () => {
    for (const { on: boards } of cards)
      for (const { name, kind } of boards)
        for (const id of repoSceneParts(name)) {
          const { title, maker, number } = partOf(id);
          for (const words of [id, title, maker, number])
            if (words != null) expect(findBlocks(cards, words, kind ?? null).map((card) => sameBlock(card.name)[0]), `${name}: ${words}`).toContain(sameBlock(name)[0]);
        }
  });

  it.each([
    // A letter too many, one missing, two swapped.
    ["olled", "oled"],
    ["servoo", "servo"],
    ["buzer", "buzzer"],
    ["themometer", "thermometer"],
    ["joystik", "joystick"],
    ["temprature sensor", "temperature sensor"],
    ["sevro", "servo"],
  ])("offers for %s: %s", (words, meant) => {
    expect(find(words)).toEqual([]);
    expect(nearest(cards, parts, words)).toBe(meant);
  });

  it.each(["solar", "torch", "sleep", "shaft", "seeed", "lever", "width", "though", "fan", "pump", "gps", "relay", "heart"])("offers nothing for %s", (words) => {
    expect(nearest(cards, parts, words)).toBeUndefined();
  });

  it("shows the part a word finds before it takes the word for a typo", () => {
    for (const [words, part] of [
      ["wired", "ds18b20"],
      ["oledd", "oled-ssd1306-128x64"],
    ] as const) {
      expect(find(words), words).toEqual([]);
      expect(answer(parts, words).map(({ name }) => name), words).toContain(part);
      expect(nearest(cards, parts, words), words).toBeUndefined();
    }
  });

  it("offers nothing for a word orbe knows, or one far from them all", () => {
    for (const words of ["dht22", "stepper", "submarine", "gps", "camera", "weight", "aosong", ""]) expect(nearest(cards, parts, words), words).toBeUndefined();
    for (const { name, title, maker, number } of parts) for (const words of [name, title, maker, number]) expect(nearest(cards, parts, words ?? "")).toBeUndefined();
  });

  it("finds no Block for a thing none has, and the part when orbe has it", () => {
    for (const words of ["dht22", "stepper", "submarine"]) expect(find(words), words).toEqual([]);
    expect(answer(parts, "dht22").map(({ name }) => name)).toEqual(["dht22"]);
  });

  it("promises a move to another board only where the board can do it", () => {
    const line = (words: string, board: "arduino" | "esp32" | "esp32-s3") => elsewhereLine(findBlocks(cards, words), board);
    expect(line("wifi", "arduino")).toBe("An Arduino Nano or Uno has no Wi-Fi. There are 4 for ESP32 and ESP32-S3, which have it.");
    expect(line("mqtt", "arduino")).toBe("An Arduino Nano or Uno has no Wi-Fi. There is one for ESP32 and ESP32-S3, which have it.");
    expect(line("touchscreen", "arduino")).toBe("There is one for ESP32-S3, on a device with everything built in.");
    expect(line("bme280", "arduino")).toBe("There are 2 for ESP32 and ESP32-S3. Your agent can adapt one to your board.");
    expect(line("clock", "arduino")).toBe("An Arduino Nano or Uno has no Wi-Fi. There is one for ESP32-S3, which has it.");
    expect(line("rotary encoder", "esp32")).toBe("There is one for Arduino and ESP32-S3. Your agent can adapt it to your board.");
    expect(line("keypad", "esp32-s3")).toBe("There is one for Arduino. Your agent can adapt it to your board.");
  });
});

it("says what else a Block takes, for Blocks it has and in a sentence", () => {
  const said = repoItems("blocks").existing.flatMap((id) => alsoNeeds(id) ?? []);
  expect(said).toHaveLength(16);
  for (const line of said) expect(line).toMatch(/^You also need (a|four) [^.]*\.$/);
  expect(alsoNeeds("nano-aa-pack")).toBe("You also need four AA cells for the holder.");
  expect(alsoNeeds("nano-button-led")).toBeNull();
  // Modules whose shop sells them without pins, or with the pins loose, so they need soldering first.
  const bare = ["neopixel-stick-8", "neopixel-ring-16", "lcd-st7789-240x240", "lcd1602", "keypad-4x4", "gy-521", "gy-bme280", "gy-bmp280"];
  for (const id of repoItems("blocks").listed)
    if (repoSceneParts(id).some((part) => bare.includes(part))) expect(alsoNeeds(id), id).toMatch(/a soldering iron.* pins? /);
});

describe("the Blocks' groups and projects", () => {
  const blocks = repoItems("blocks");

  it("has a line for every Block and for no other", () => {
    expect(blocks.listed.filter((id) => BLOCK_NOTES[id] === undefined)).toEqual([]);
    expect(Object.keys(BLOCK_NOTES).filter((id) => !blocks.existing.includes(id))).toEqual([]);
    expect(() => blockNote("no-such-block")).toThrow(/no-such-block/);
  });

  it("shows a part the site lists on each project's button", () => {
    const { listed } = repoItems("parts");
    expect(Object.values(BLOCK_NOTES).filter(({ project }) => !listed.includes(project.part))).toEqual([]);
  });

  it("reads on from I want to build, and ends without a period", () => {
    for (const { project } of Object.values(BLOCK_NOTES)) {
      expect(project.text).toMatch(/^(a|an) .*[^.\s]$/);
      expect(project.text.length).toBeLessThanOrEqual(64);
      expect(project.name.length).toBeLessThanOrEqual(20);
    }
  });

  it("puts every Block in one group, in the groups' order", () => {
    const cards = Object.keys(BLOCK_NOTES).map((name): BlockCard => ({ group: blockNote(name).group, on: [on({ name })] }));
    const groups = groupBlocks(findBlocks(cards));
    expect(groups.map((group) => group.id)).toEqual(BLOCK_GROUPS.map((group) => group.id));
    expect(groups.flatMap((group) => group.blocks.map((block) => block.name)).sort()).toEqual(blocks.listed);
    for (const id of CHOSEN_BLOCKS) expect(blocks.listed).toContain(id);
  });
});

it("says a Block's title without its board, and its wires", () => {
  expect(shortTitle("Button and LED on a Nano")).toBe("Button and LED");
  expect(shortTitle("Button and LED on an ESP32-DevKitC")).toBe("Button and LED");
  expect(shortTitle("Hello on a 0.96 inch OLED")).toBe("Hello on a 0.96 inch OLED");
  expect([wiresText(0), wiresText(1), wiresText(4)]).toEqual(["no wires", "1 wire", "4 wires"]);
  expect(boardName("nano-board", "Nano (CH340 clone)").short).toBe("Nano");
  expect(boardName("new-board", "A new board").long).toBe("A new board");
});

it("asks the agent to start from the Block, after what the visitor wants", () => {
  const message = agentMessage("a doorbell.", "", "nano-button-led");
  expect(`${message.before}${message.idea}${message.after}`).toBe(`I want to build a doorbell.
Start from the orbe Block nano-button-led.
Use orbe to design and test it before I buy parts.
If orbe is not installed, run: ${INSTALL}
Then run \`orbe skills get core\` and follow it.`);
  expect(agentMessage("a doorbell", "").after).not.toContain("Block");
});
