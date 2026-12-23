import { existsSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { BLOCK_ORDER, orderBlocks } from "./block-order.ts";

const BLOCKS = resolve(import.meta.dirname, "../../../blocks");

describe("the order of the Blocks page", () => {
  it("places every Block of the repo, once", () => {
    const blocks = readdirSync(BLOCKS).filter((name) => existsSync(join(BLOCKS, name, "block.jsonc")));
    expect(blocks.length).toBeGreaterThan(0);
    expect(blocks.filter((name) => !BLOCK_ORDER.includes(name)), "add these to BLOCK_ORDER in block-order.ts").toEqual([]);
    expect(new Set(BLOCK_ORDER).size).toBe(BLOCK_ORDER.length);
  });

  it("puts a Block the list does not name last", () => {
    const names = ["gone", "devkitc-wifi-ntp-clock", "nano-button-led"];
    expect(orderBlocks(names.map((name) => ({ name }))).map((block) => block.name)).toEqual(["nano-button-led", "devkitc-wifi-ntp-clock", "gone"]);
  });
});
