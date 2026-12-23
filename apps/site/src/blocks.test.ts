import { agentMessage, INSTALL } from "@orbe/brand/message";
import { describe, expect, it } from "vitest";
import {
  BLOCK_GROUPS,
  BLOCK_NOTES,
  type BlockCard,
  type BlockOn,
  blockNote,
  boardName,
  CHOSEN_BLOCKS,
  findBlocks,
  groupBlocks,
  sameBlock,
  shortTitle,
  wiresText,
} from "./blocks";
import { repoItems } from "./test-repo";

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
    expect(sameBlock("uno-button-led")).toEqual(["nano-button-led", "uno-button-led", "devkitc-button-led"]);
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
