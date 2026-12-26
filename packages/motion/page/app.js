// Trial. The page: pick a build, press its button, and watch. `data` holds the package and each
// build's files, gzipped and in base64, so the page is one file and opens with no server.
import { Stage } from "./stage.js";

const BUILDS = {
  arm: {
    say: "A servo lifts a weight on a 100 mm arm. Press to lift it, and press again to lower it.",
    picks: [["Load", ["100 g", []], ["200 g, too heavy", ["./load-100", "./load-200"]]]],
    reads: [["Arm above level", "@arm.turn", "°"], ["Nano 5V pin", "@nano.5V", " V"], ["Drawn from USB", "@usb.host.i", " mA"]],
  },
  lid: {
    say: "A servo in the box opens the lid with a crank and a rod. Press to open it, and press again to shut it.",
    picks: [],
    reads: [["Lid", "@lid.turn", "°"], ["Servo", "@servo.angle", "°"], ["Drawn from USB", "@usb.host.i", " mA"]],
  },
  cart: {
    say: "The cart carries its own circuit. Press to drive, and press again to coast. The ramp starts after 600 mm.",
    picks: [["Gear", ["20 to 1", []], ["4 to 1, too tall", ["\"ratio\": 20", "\"ratio\": 4"]], ["80 to 1", ["\"ratio\": 20", "\"ratio\": 80"]]]],
    reads: [["Driven", "@chassis.x", " mm"], ["Motor", "@motor.rpm", " rpm"], ["Motor current", "@motor.i", " mA"]],
  },
};
const ENGINE = ["Moved by", ["orbe's own", []], ["Rapier", ["\"motion\": {", "\"motion\": { \"engine\": \"rapier\","]]];
const $ = (id) => document.getElementById(id);
const unpack = async (text) => {
  const bytes = Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
  return new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"))).arrayBuffer());
};
const embedded = (id) => unpack($(id).textContent);

const canvas = $("view"), paint = canvas.getContext("2d");
let worker, bundles, stage, scene, frame, name = "arm", id = 0, asked = new Map(), dirty = false, chosen = {}, clock = [];

async function start() {
  const source = new TextDecoder().decode(await embedded("worker"));
  worker = new Worker(URL.createObjectURL(new Blob([source], { type: "text/javascript" })));
  worker.onmessage = (event) => hear(JSON.parse(event.data));
  worker.onerror = (event) => say(`The simulator stopped: ${event.message}`);
  worker.postMessage({ wasm: await embedded("wasm") });
  const packed = await embedded("files"), length = new DataView(packed.buffer).getUint32(0, true);
  const index = JSON.parse(new TextDecoder().decode(packed.subarray(4, 4 + length)));
  bundles = Object.fromEntries(Object.entries(index).map(([build, files]) => [build, files.map(([path, at, size]) => [path, packed.slice(4 + length + at, 4 + length + at + size)])]));
  for (const tab of document.querySelectorAll("[data-build]")) tab.onclick = () => { chosen = {}; open(tab.dataset.build); };
  $("again").onclick = () => open(name);
  const push = $("push"), down = (is) => (event) => { event.preventDefault(); push.classList.toggle("down", is); command({ cmd: is ? "press" : "release", ref: "@btn" }); };
  push.onpointerdown = (event) => { push.setPointerCapture(event.pointerId); down(true)(event); };
  push.onpointerup = push.onpointercancel = down(false);
  push.onkeydown = (event) => { if ([" ", "Enter"].includes(event.key) && !event.repeat) down(true)(event); };
  push.onkeyup = (event) => { if ([" ", "Enter"].includes(event.key)) down(false)(event); };
  canvas.onpointerdown = (event) => canvas.setPointerCapture(event.pointerId);
  canvas.onpointermove = (event) => {
    if (!event.buttons || !stage) return;
    stage.view.turn -= event.movementX * 0.4;
    stage.view.up = Math.min(85, Math.max(3, stage.view.up + event.movementY * 0.3));
    dirty = true;
  };
  canvas.addEventListener("wheel", (event) => { event.preventDefault(); if (stage) { stage.view.far *= 1.001 ** event.deltaY; dirty = true; } }, { passive: false });
  setInterval(read, 100);
  requestAnimationFrame(show);
  open("arm");
}

function open(build) {
  name = build;
  stage = scene = frame = null;
  asked.clear();
  clock = [];
  const { say: line, picks, reads } = BUILDS[build];
  say(line);
  $("warn").textContent = "";
  for (const tab of document.querySelectorAll("[data-build]")) tab.setAttribute("aria-pressed", tab.dataset.build === build);
  $("picks").replaceChildren(...[...picks, ENGINE].map(([label, ...options], which) => {
    const row = document.createElement("div");
    row.append(Object.assign(document.createElement("span"), { textContent: label }));
    options.forEach(([text], k) => {
      const button = Object.assign(document.createElement("button"), { type: "button", textContent: text });
      button.setAttribute("aria-pressed", (chosen[label] ?? 0) === k);
      button.onclick = () => { chosen[label] = k; open(build); };
      row.append(button);
    });
    return row;
  }));
  $("reads").replaceChildren(...reads.map(([label], k) => {
    const box = document.createElement("div");
    box.append(Object.assign(document.createElement("span"), { textContent: label }), Object.assign(document.createElement("b"), { id: `read${k}`, textContent: "…" }));
    return box;
  }));
  let text = new TextDecoder().decode(bundles[build].find(([path]) => path === "scene.jsonc")[1]);
  for (const [label, ...options] of [...picks, ENGINE]) {
    const [from, to] = options[chosen[label] ?? 0][1];
    if (from) text = text.replace(from, to);
  }
  const files = bundles[build].map(([path, bytes]) => [path, path === "scene.jsonc" ? new TextEncoder().encode(text) : bytes]);
  worker.postMessage({ name: build, files });
}

const say = (text) => { $("say").textContent = text; };
const command = (body) => { id += 1; worker.postMessage(JSON.stringify({ id, ...body })); return id; };

function hear(message) {
  if (message.type === "scene") {
    scene = message;
    const files = new Map(bundles[name]);
    stage = new Stage(name, scene, (url) => files.get(url.replace(/^\//, "")) ?? files.get(url.split("/").slice(-2).join("/")), canvas.width, canvas.height);
  } else if (message.type === "frame" && stage) {
    frame = message;
    dirty = true;
    $("warn").textContent = message.fault ?? (message.warning ? `orbe warns: ${message.warning.message}` : "");
  } else if (message.type === "closed") say(message.reason);
  else if (message.type === "reply" && asked.has(message.id)) {
    const [k, unit] = asked.get(message.id), data = message.reply?.data, value = data?.value?.v ?? data?.value;
    asked.delete(message.id);
    if (value === undefined || !$(`read${k}`)) return;
    const shown = unit === " mA" ? Math.abs(value) * 1000 : unit === " mm" ? value * 1000 : value;
    $(`read${k}`).textContent = `${shown.toFixed(unit === " V" ? 2 : unit === "°" ? 1 : 0)}${unit}`;
  }
}

function read() {
  if (!stage || asked.size > 3) return;
  BUILDS[name].reads.forEach(([, ref, unit], k) => asked.set(command({ cmd: "get", ref }), [k, unit]));
}

function show() {
  if (dirty && stage && frame) {
    dirty = false;
    const start = performance.now();
    paint.putImageData(new ImageData(stage.draw(frame), canvas.width, canvas.height), 0, 0);
    const now = performance.now();
    clock.push([now, frame.t_ps / 1e9]);
    if (clock.length > 40) clock.shift();
    const [then, before] = clock[0], pace = (frame.t_ps / 1e9 - before) / (now - then || 1);
    $("time").textContent = `${(frame.t_ps / 1e12).toFixed(1)} s simulated, ${pace > 0.97 ? "real speed" : `${pace.toFixed(2)} of real speed`}, ${(now - start).toFixed(0)} ms to draw`;
  }
  requestAnimationFrame(show);
}

start();
