// The Worker that runs one Block for a viewer, in a browser as a module Worker and in node as a
// `worker_threads` Worker. The page first posts `{ type: "open", name, files }`, where `files` is
// an array of `[path, Uint8Array]` in the layout `Block.add` reads, then each command as the JSON
// text a viewer sends on a live session's WebSocket. The Worker posts back the JSON text of each
// message that WebSocket sends: `scene`, `frame` and `reply`, and `closed` when the Block does not
// open. In a browser it first posts `{"type":"loading"}` for each piece of the engine that
// arrives, so a page can tell a slow line from a dead one. While `play` runs it ticks every
// `tickMs()` of wall time, and it is the only clock. A Block whose chips need a file orbe carries,
// such as the ESP32-S3 ROM, opens once the Worker has read that file, which the package ships
// beside it.
import init, { Block, Session, giveBuiltIn, tickMs } from "./orbe_wasm.js";

const pending = [];
let receive = (data) => pending.push(data);
let post;
// Runs `goOn` once the commands that wait have run.
let soon;
// The bytes of a file the package ships beside this Worker, such as a chip's ROM.
let readBeside;
// Why the engine did not load, so each `open` is answered with `closed` rather than nothing.
let failed = null;
try {
  if (typeof self === "undefined") {
    const { parentPort } = await import("node:worker_threads");
    const { readFile } = await import("node:fs/promises");
    parentPort.on("message", (data) => receive(data));
    post = (text) => parentPort.postMessage(text);
    // Node hands a port up to 1000 messages in a row, so a message to itself would go first.
    soon = () => setImmediate(goOn);
    readBeside = async (name) => new Uint8Array(await readFile(new URL(`./${name}`, import.meta.url)));
    await init({ module_or_path: await readFile(new URL("./orbe_wasm_bg.wasm", import.meta.url)) });
  } else {
    self.onmessage = (event) => receive(event.data);
    post = (text) => self.postMessage(text);
    // A browser holds a timer back 4 ms once timers follow each other, which would slow a slow
    // engine further. A message to itself has no such wait.
    const turn = new MessageChannel();
    turn.port1.onmessage = goOn;
    soon = () => turn.port2.postMessage(null);
    readBeside = async (name) => {
      const response = await fetch(new URL(`./${name}`, import.meta.url));
      if (!response.ok) throw new Error(`${name} answered ${response.status}`);
      return new Uint8Array(await response.arrayBuffer());
    };
    const engine = await fetch(new URL("./orbe_wasm_bg.wasm", import.meta.url));
    // The copy counts what arrives. `init` compiles the response itself as it streams in.
    const arriving = engine.ok ? engine.clone().body?.getReader() : undefined;
    const count = async () => {
      while (!(await arriving.read()).done) post('{"type":"loading"}');
    };
    if (arriving !== undefined) count().catch(() => {});
    await init({ module_or_path: engine });
  }
} catch (error) {
  failed = `the simulator did not load: ${error?.message ?? error}`;
}

const tick = failed === null ? tickMs() : 0;
let session = null;
// The timer of the next tick, or `SOON` while the rest of a tick waits for its turn, or null.
let timer = null;
const SOON = 0;
// When the last call of `session.tick` was, when the tick that runs began, and whether it ended.
let last = 0;
let began = 0;
let ended = true;

const flush = () => {
  for (const text of session.messages()) post(text);
};

function goOn() {
  if (timer === SOON) play();
}

function play() {
  const now = performance.now();
  if (ended) began = now;
  // A tick a slow engine has not ended goes on in the next call, after any command that waits.
  ended = session.tick(now - last);
  last = now;
  flush();
  if (!session.playing()) {
    timer = null;
  } else if (ended) {
    timer = setTimeout(play, Math.max(0, began + tick - performance.now()));
  } else {
    timer = SOON;
    soon();
  }
}

// A file the Block's chips need, such as a ROM, is fetched once, only for a Block that needs it.
// Messages that arrive meanwhile wait in `waiting`.
let waiting = null;

async function open({ name, files }) {
  const block = new Block();
  for (const [path, bytes] of files) block.add(path, bytes);
  try {
    for (const file of block.builtInsNeeded()) {
      const bytes = await readBeside(file).catch((error) => {
        throw new Error(`the simulator did not find ${file} beside it: ${error?.message ?? error}`);
      });
      giveBuiltIn(file, bytes);
    }
    session = Session.open(name, block);
  } catch (error) {
    post(JSON.stringify({ type: "closed", reason: error.message }));
    return;
  }
  flush();
}

receive = (data) => {
  if (failed !== null) {
    if (data?.type === "open") post(JSON.stringify({ type: "closed", reason: failed }));
    return;
  }
  if (waiting !== null) {
    waiting.push(data);
    return;
  }
  if (session === null) {
    if (data?.type === "open") {
      waiting = [];
      open(data).finally(() => {
        const later = waiting;
        waiting = null;
        for (const each of later) receive(each);
      });
    }
    return;
  }
  session.command(data);
  flush();
  if (session.playing() && timer === null) {
    last = performance.now();
    ended = true;
    timer = setTimeout(play, tick);
  } else if (!session.playing() && timer !== null) {
    clearTimeout(timer);
    timer = null;
  }
};
for (const data of pending.splice(0)) receive(data);
