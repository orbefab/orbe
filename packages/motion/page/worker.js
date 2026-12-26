// Trial. Runs one build at a time off the page's own thread. `page.mjs` puts the package's code
// before this, so `initSync`, `Block` and `Session` are here already.
let session = null, timer = null, last = 0;
const flush = () => { for (const text of session.messages()) postMessage(text); };
function play() {
  const now = performance.now();
  session.tick(now - last);
  last = now;
  flush();
  timer = setTimeout(play, Math.max(0, last + 16 - performance.now()));
}
onmessage = ({ data }) => {
  if (data.wasm) return void initSync({ module: data.wasm });
  if (data.files) {
    clearTimeout(timer);
    session?.free();
    session = null;
    const block = new Block();
    for (const [path, bytes] of data.files) block.add(path, bytes);
    try { session = Session.open(data.name, block); } catch (error) { return void postMessage(JSON.stringify({ type: "closed", reason: error.message })); }
    flush();
    session.command('{"id": 0, "cmd": "play"}');
    last = performance.now();
    return play();
  }
  session?.command(data);
  if (session) flush();
};
