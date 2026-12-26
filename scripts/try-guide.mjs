// Stands in for what `orbe` would do with a project's guide.jsonc: joins the steps an agent wrote with
// the holes, colours and names of `orbe facts --json`, and stops at a step that is not true.
//   node scripts/try-guide.mjs <project> <out.json>       ORBE names the orbe to ask
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";

const [project, out] = process.argv.slice(2).map((path) => resolve(path));
const env = { ...process.env, DO_NOT_TRACK: "1", ORBE_NO_COUNT: "1" };
const facts = JSON.parse(execFileSync(process.env.ORBE ?? "orbe", ["facts", "--json"], { cwd: project, encoding: "utf8", env, maxBuffer: 1 << 28 })).data;
const jsonc = (text) =>
  JSON.parse(text.replace(/("(?:\\.|[^"\\])*")|\/\/[^\n]*|\/\*[^]*?\*\//g, (_, s) => s ?? "").replace(/("(?:\\.|[^"\\])*")|,(?=\s*[}\]])/g, (_, s) => s ?? ""));
const plan = jsonc(readFileSync(join(project, "guide.jsonc"), "utf8"));

const bad = [];
const uses = Object.fromEntries(facts.parts.flatMap((part) => part.uses.map((use) => [use.ref, { ...use, title: part.title, bands: part.bands }])));
const wires = Object.fromEntries(facts.wires.map((wire) => [wire.id, wire]));
const boards = facts.boards.map(({ ref }) => ref);
const list = (words) => (words.length > 1 ? `${words.slice(0, -1).join(", ")} and ${words.at(-1)}` : (words[0] ?? ""));
const cap = (word) => word[0].toUpperCase() + word.slice(1);

const holes = (name) => {
  const rows = {};
  for (const { say } of uses[name]?.legs ?? []) (rows[say[0]] ??= []).push(Number(say.slice(1)));
  return list(
    Object.entries(rows)
      .sort()
      .flatMap(([row, columns]) => (columns.length > 2 ? [`${row}${Math.min(...columns)} to ${row}${Math.max(...columns)}`] : columns.sort((a, b) => a - b).map((column) => row + column))),
  );
};
const fill = (text, at) =>
  text?.replace(/\{(\w+)(?::(\w+))?\}/g, (_, name, what) => {
    const said = what === "bands" ? uses[name]?.bands?.four?.split(" ").join(", ") : what === "faces" ? uses[name]?.faces?.[0]?.points : holes(name);
    if (!said) bad.push(`step ${at}: orbe knows no ${what ?? "holes"} of ${name}`);
    return said;
  });

// Front and back only when both sides of a board are in use.
const sides = new Set(facts.boards.flatMap((board) => board.rails.filter((rail) => rail.used.length).map((rail) => rail.say.split(" ")[0])));
const end = ({ say, at }) => {
  const rail = say.match(/^(\w+) ([+-]) rail at \d+$/);
  if (rail) return { say: `${sides.size > 1 ? (rail[1] === "bottom" ? "front " : "back ") : ""}${rail[2] === "-" ? "−" : "+"} rail` };
  const [ref, pin] = at.split(".");
  if (boards.includes(ref)) return { say };
  const mark = uses[ref]?.marks?.find((each) => each.pin === pin)?.mark;
  return { on: plan.call?.[ref]?.short ?? ref, say: mark?.replace(/ wire$/, "") ?? pin };
};
const wireRow = (id) => {
  const { from, to, hex, colour } = wires[id];
  return { between: [from.at, to.at], colour: hex, called: cap(colour), ends: [end(from), end(to)] };
};

const program = (ref) => {
  const found = facts.programs.find((each) => each.ref === ref);
  if (!found) {
    bad.push(`orbe knows no program for ${ref}`);
    return undefined;
  }
  return {
    file: basename(found.sketch),
    source: readFileSync(join(project, found.sketch), "utf8"),
    board: found.load.arduino_ide,
    ...(plan.library ? { library: plan.library } : {}),
    ...(found.load.if_it_fails ? { older: found.load.if_it_fails.match(/"([^"]+)"/)?.[1] } : {}),
  };
};

// orbe's battery holder has no named node for its cells yet, so its materials name them here.
const CELLS = { "battery-aa-4x": ["mat_1", "mat_2", "mat_3"] };
const partOf = Object.fromEntries(facts.parts.flatMap((part) => part.uses.map(({ ref }) => [ref, part.part])));

const seen = new Set();
const steps = plan.steps.map((step, k) => {
  const at = k + 1;
  for (const name of step.add ?? []) {
    if (!uses[name] && !wires[name]) bad.push(`step ${at}: the scene has no ${name}`);
    if (seen.has(name)) bad.push(`step ${at}: ${name} is there already`);
    seen.add(name);
  }
  for (const text of [step.title, step.text, step.look]) if (/\b[a-j]\d{1,2}\b/.test(text ?? "")) bad.push(`step ${at}: "${text}" holds a hole typed by hand. Write {name} for the part`);
  const { turn, up, close } = step;
  return {
    title: step.title,
    text: fill(step.text, at),
    look: fill(step.look, at),
    parts: (step.add ?? []).filter((name) => uses[name]),
    wires: (step.add ?? []).filter((name) => wires[name]).map(wireRow),
    ...(step.program ? { program: program(step.program) } : {}),
    ...(step.fill ? { fills: [{ part: step.fill, nodes: CELLS[partOf[step.fill]] ?? [] }] } : {}),
    ...Object.fromEntries(Object.entries({ turn, up, close }).filter(([, value]) => value !== undefined)),
  };
});
const left = [...Object.keys(uses), ...Object.keys(wires)].filter((name) => !seen.has(name) && !boards.includes(name));
if (left.length) bad.push(`no step adds ${left.join(", ")}`);
if (bad.length) {
  console.error(bad.join("\n"));
  process.exit(1);
}

const shop = (each, name) => (plan.call?.[name]?.shop === false || !each.buy?.[0] ? {} : { shop: { seller: each.buy[0].seller, url: each.buy[0].url } });
const need = (refs, each) => {
  const own = plan.call?.[refs[0]]?.name;
  return { count: refs.length, name: own ?? each.title, ...shop(each, refs[0]) };
};
const jumpers = { pin: [], socket: [] };
for (const { from, to, hex } of facts.wires) if (from.takes && to.takes) jumpers[from.takes === "socket" || to.takes === "socket" ? "socket" : "pin"].push(hex);
const guide = {
  title: plan.title,
  text: plan.text,
  needs: [
    ...facts.boards.map((board) => need([board.ref], board)),
    ...facts.parts.map((part) => need(part.uses.map(({ ref }) => ref), part)),
    ...Object.entries(jumpers)
      .filter(([, colours]) => colours.length)
      .map(([kind, colours]) => ({ count: colours.length, name: kind === "pin" ? "Jumper wires, pins on both ends" : "Jumper wires, a pin on one end and a socket on the other", note: "Any colour works.", colours })),
  ],
  plugs: Object.fromEntries(Object.values(uses).filter(({ sits }) => sits.into).map(({ ref, sits }) => [ref, sits.into])),
  steps,
  end: plan.end,
};
writeFileSync(out, JSON.stringify(guide));
console.log(`${out}: ${steps.length} steps, ${JSON.stringify(guide).length} bytes`);
