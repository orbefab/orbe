// Says what is wrong with a project's things.jsonc, and what would be right, with no browser.
// usage: node check.mjs <project folder>
import { readFileSync } from "node:fs";
import { Bench, inputText, problemText, readThings } from "../packages/viewer/src/things";
import { sensesOf } from "../packages/viewer/src/senses";
import { openProject } from "./project.mjs";

const [asked] = process.argv.slice(2);
if (asked === undefined) {
  console.error("usage: node check.mjs <project folder>");
  process.exit(2);
}
const pack = new URL("./", import.meta.url);
const opened = await openProject(asked, new URL("orbe-wasm/", pack)).catch((error: unknown) => {
  console.error(`the scene does not open: ${error instanceof Error ? error.message : String(error)}`);
  process.exit(1);
});
const senses = sensesOf(readFileSync(new URL("senses.jsonc", pack), "utf8"));
const bench = new Bench(opened.scene, senses);
const whole = (value: number) => Math.round(value);
console.log("Sensors in this scene:");
for (const { path, sense, input, eye, looks } of bench.sensors) {
  const way = looks.z > 0.7 ? "up" : `sideways, so x goes ${Math.abs(looks.x) > Math.abs(looks.y) ? (looks.x > 0 ? "right" : "left") : looks.y > 0 ? "to the back" : "to the front"}`;
  console.log(sense.by === "leaning" ? `  @${path} feels how a person leans the build` : `  @${path} senses ${sense.what} (${input}). It is ${whole(eye.z)} mm above the bench at [${whole(eye.x)}, ${whole(eye.y)}], and looks ${way}`);
}
if (bench.sensors.length === 0) console.log("  none");
if (opened.things === null) {
  console.error(`There is no things.jsonc beside the scene in ${opened.folder}.`);
  process.exit(1);
}
const { things, problems } = readThings(opened.things, opened.scene, senses, bench);
for (const { name, input, from, to, whileMoving } of things) console.log(`${name}: ${input.name} ${whileMoving ? "is on while it moves" : `goes from ${inputText(input, from)} to ${inputText(input, to)}`}`);
for (const problem of problems) console.error(`wrong: ${problemText(problem)}`);
console.log(problems.length === 0 ? "things.jsonc is right." : `${problems.length} to put right.`);
process.exit(problems.length === 0 ? 0 : 1);
