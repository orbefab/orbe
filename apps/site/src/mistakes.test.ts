import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { loadBlock } from "@orbe/viewer/registry";
import { expect, test } from "vitest";
import { MISTAKES, type Mistake, readSnapshot, told, withMistake } from "./mistakes";

// Runs every mistake in the engine the page runs, so a changed engine, part or Block that no longer
// says what the words say fails here. scripts/site.sh builds both folders.
const INPUT = resolve(import.meta.dirname, "../../../.scratch/site");
const built = existsSync(join(INPUT, "wasm/orbe_wasm_bg.wasm")) && existsSync(join(INPUT, "registry/index.json"));

interface Session {
  command(text: string): void;
  tick(ms: number): void;
  messages(): string[];
}

async function run(mistake: Mistake, wrong: boolean) {
  const at = (name: string) => join(INPUT, "wasm", name);
  const wasm = await import(/* @vite-ignore */ pathToFileURL(at("orbe_wasm.js")).href);
  wasm.initSync({ module: readFileSync(at("orbe_wasm_bg.wasm")) });
  const good = await loadBlock(pathToFileURL(join(INPUT, "registry/index.json")), mistake.block, async (url) => new Uint8Array(readFileSync(url)));
  const block = new wasm.Block();
  for (const [path, bytes] of (wrong ? withMistake(good, mistake) : good).files) block.add(path, bytes);
  for (const file of block.builtInsNeeded()) wasm.giveBuiltIn(file, readFileSync(at(file)));
  const session: Session = wasm.Session.open(mistake.block, block);
  const ask = (command: object) => {
    session.command(JSON.stringify({ id: 1, ...command }));
    const reply = session.messages().map((text) => JSON.parse(text)).find(({ type }) => type === "reply").reply;
    expect(reply.ok).toBe(true);
    return reply.data;
  };
  let peak = 0;
  const wait = (ms: number) => {
    for (let t = 0; t < ms; t += 10) session.tick(10);
    peak = Math.max(peak, readSnapshot(ask({ cmd: "snapshot" }), mistake).value);
  };
  ask({ cmd: "play" });
  wait(400);
  ask({ cmd: "press", ref: `@${mistake.button}` });
  wait(400);
  if (mistake.after === "release") {
    ask({ cmd: "release", ref: `@${mistake.button}` });
    wait(400);
  }
  const data = ask({ cmd: "snapshot" });
  const led = data.parts.find(({ refs }: { refs: string[] }) => refs.includes("led1"))?.value?.state;
  return { ...readSnapshot(data, mistake), peak, led, diagnostics: data.diagnostics };
}

test.skipIf(!built).each(MISTAKES)("orbe says what the page says of $id", { timeout: 60_000 }, async (mistake) => {
  const right = await run(mistake, false);
  const wrong = await run(mistake, true);
  expect(right.warned).toEqual([]);
  for (const warning of mistake.warns) expect(wrong.warned).toContain(warning);
  const { meter } = mistake;
  if (meter !== undefined) {
    expect(right.peak).toBeGreaterThan(0);
    expect(right.peak).toBeLessThan(meter.limit);
    expect(wrong.peak).toBeGreaterThan(meter.limit);
    const { data } = wrong.diagnostics.find(({ code, refs }: { code: string; refs: string[] }) => `${code} ${refs[0]}` === mistake.warns[0]);
    expect(data.limit ?? data.high).toBeCloseTo(meter.limit, 3);
  }
  // The words that hold a claim of their own.
  if (mistake.id === "led-resistor") {
    expect(wrong.peak / 0.03).toBeGreaterThan(2.75);
    expect(wrong.peak / 0.03).toBeLessThan(3.25);
    expect(wrong.peak / 2).toBeGreaterThan(0.04);
  }
  if (mistake.id === "button-resistor") expect([right.led, wrong.led]).toEqual(["off", "lit"]);
  for (const way of [mistake.right, mistake.wrong]) expect(told(way.after, mistake, wrong.peak)).not.toMatch(/[{}]/);
});
