import { agentMessage, INSTALL } from "@orbe/brand/message";
import { describe, expect, it } from "vitest";
import { BLOCK_GROUPS, BLOCK_NOTES, blockNote, boardName, CHOSEN_BLOCKS, groupBlocks, shortTitle, wiresText } from "./blocks";
import { repoItems } from "./test-repo";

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
    const groups = groupBlocks(blocks.listed.map((name) => ({ name })));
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
