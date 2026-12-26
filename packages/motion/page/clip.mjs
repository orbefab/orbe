// Trial. Draws a clip of a build with no browser and no graphics card.
//   node clip.mjs <package folder> <arm|lid|cart> <out.mp4> <seconds> <press at s,s> [old=new ...]
import { spawn } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "./files.mjs";
import { Stage } from "./stage.js";

const [folder, name, out, seconds, presses, ...swaps] = process.argv.slice(2);
const pkg = pathToFileURL(resolve(folder) + "/");
const { initSync, Block, Session } = await import(new URL("orbe_wasm.js", pkg));
initSync({ module: readFileSync(new URL("orbe_wasm_bg.wasm", pkg)) });
const files = new Map(build(name));
let scene = files.get("scene.jsonc").toString();
for (const swap of swaps) { const [from, to] = swap.split("="); if (!scene.includes(from)) throw new Error(from); scene = scene.replace(from, to); }
files.set("scene.jsonc", Buffer.from(scene));
const block = new Block();
for (const [path, bytes] of files) block.add(path, bytes);
const session = Session.open(name, block);
const [opened, first] = session.messages().map((text) => JSON.parse(text));
const [W, H, FPS] = [960, 540, 30];
const stage = new Stage(name, opened, (url) => files.get(url.replace(/^\//, "")) ?? files.get(url.split("/").slice(-2).join("/")), W * 2, H * 2);
const still = !out.endsWith(".mp4");
const video = still ? null : spawn("ffmpeg", ["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", `${W * 2}x${H * 2}`, "-r", FPS, "-i", "-",
  "-vf", `scale=${W}:${H}:flags=area`, "-c:v", "libx264", "-crf", "24", "-preset", "slow", "-pix_fmt", "yuv420p", "-movflags", "+faststart", out], { stdio: ["pipe", "inherit", "inherit"] });
const at = presses.split(",").filter(Boolean).map(Number);
let id = 0, frame = first, spent = 0;
const send = (cmd) => {
  session.command(JSON.stringify({ id: ++id, ...cmd }));
  for (const text of session.messages()) { const m = JSON.parse(text); if (m.type === "frame") frame = m; else if (m.type === "reply" && !m.reply.ok) throw new Error(text); }
};
send({ cmd: "play" });
for (let k = 0; k < seconds * FPS; k++) {
  for (const s of at) {
    if (k === Math.round(s * FPS)) send({ cmd: "press", ref: "@btn" });
    if (k === Math.round(s * FPS) + 3) send({ cmd: "release", ref: "@btn" });
  }
  for (let part = 0; part < 4; part++) session.tick(1000 / FPS / 4);
  for (const text of session.messages()) { const m = JSON.parse(text); if (m.type === "frame") frame = m; }
  if (still && k < seconds * FPS - 1) continue;
  const start = performance.now(), rgba = stage.draw(frame);
  spent += performance.now() - start;
  if (still) writeFileSync(out, Buffer.concat([Buffer.from(`P7\nWIDTH ${W * 2}\nHEIGHT ${H * 2}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n`), Buffer.from(rgba)]));
  else if (!video.stdin.write(Buffer.from(rgba))) await new Promise((next) => video.stdin.once("drain", next));
}
video?.stdin.end();
console.log(`${out}: ${(spent / (still ? 1 : seconds * FPS)).toFixed(1)} ms to draw a frame, ${frame.diagnostics} warnings${frame.warning ? `, last: ${frame.warning.message}` : ""}`);
