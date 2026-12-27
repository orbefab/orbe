// The circuits the trial opens: orbe's own Blocks at the released version, copied into folders of
// their own, and the change to each that the scripted conversation makes.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const REPO = resolve(import.meta.dirname, "../../..");
/** The parts must be the ones the released program reads. */
const TAG = "v1.1.0";

interface Trial {
  readonly block: string;
  readonly edits: readonly (readonly [from: string, to: string])[];
}

export const TRIALS: Readonly<Record<string, Trial>> = {
  "button-led": {
    block: "nano-button-led",
    edits: [
      ['"led1": { "type": "led-5mm" },', '"led1": { "type": "led-5mm-green" },\n    "r3": { "type": "resistor-axial", "resistance": "220" },\n    "led2": { "type": "led-5mm-blue" },'],
      ['"led1": { "on": { "anode": "bb.c29" } },', '"r3": { "on": { "a": "bb.g25" } },\n    "led2": { "on": { "anode": "bb.h29" } },\n    "led1": { "on": { "anode": "bb.c29" } },'],
      ['"wires": [', '"wires": [\n    ["bb.e25", "bb.f25"], // D13 across the channel to r3\n    ["bb.e30", "bb.f30", { "color": "#161616" }], // led2.cathode to GND'],
    ],
  },
  "night-light": { block: "nano-light-comparator", edits: [['"led1": { "type": "led-5mm" },', '"led1": { "type": "led-5mm-yellow" },']] },
  "knob-dial": { block: "knob-dial", edits: [] },
};

const archive = (tree: string, into: string) => {
  const tar = execFileSync("git", ["archive", tree], { cwd: REPO, maxBuffer: 256 << 20 });
  execFileSync("tar", ["x", "-C", into], { input: tar });
};

/** Writes each circuit's folder fresh under `root`. */
export function prepare(root: string): void {
  for (const [name, { block }] of Object.entries(TRIALS)) {
    const folder = join(root, name);
    rmSync(folder, { recursive: true, force: true });
    mkdirSync(join(folder, "parts"), { recursive: true });
    archive(`${TAG}:blocks/${block}`, folder);
    archive(`${TAG}:parts`, join(folder, "parts"));
    // The folder is a project that reads its own parts, not a Block that reads the repo's.
    rmSync(join(folder, "block.jsonc"));
  }
}

/** Edits the scene as the scripted conversation says an AI did, or puts it back. */
export function edit(root: string, name: string, back: boolean): void {
  const trial = TRIALS[name];
  if (trial === undefined) throw new Error(`no circuit ${name}`);
  let scene = execFileSync("git", ["show", `${TAG}:blocks/${trial.block}/scene.jsonc`], { cwd: REPO, encoding: "utf8" });
  for (const [from, to] of back ? [] : trial.edits) {
    if (!scene.includes(from)) throw new Error(`the scene of ${name} has no ${from}`);
    scene = scene.replace(from, to);
  }
  const path = join(root, name, "scene.jsonc");
  if (readFileSync(path, "utf8") !== scene) writeFileSync(path, scene);
}
