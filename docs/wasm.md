# The browser package

`packages/wasm`, crate and package `orbe-wasm`, runs a Block live in a browser Web Worker. It is the scene reader and the session `orbe` runs, compiled to WebAssembly, and it speaks to the viewer in the messages a live session's WebSocket carries. A page hands it a Block's files, plays it, sends it the viewer's commands, and draws what comes back. [viewer.md](viewer.md#run-a-block-in-the-page) says how the viewer page does that.

The CLI and the Worker share one implementation of what a viewer sees. `orbe_session::viewer` reads a viewer's command, answers it, and builds the `scene` and `frame` messages on open, after each command and on each `play` tick. The session process calls it for its WebSocket, and `orbe-wasm` calls it for the Worker. The `scene` message carries the scene built once, in Rust, as [the viewer](viewer.md#how-it-draws-a-scene) draws it.

## Build

```sh
scripts/wasm.sh [OUT_DIR]
```

It builds the package into `OUT_DIR`, by default `.scratch/wasm/pkg` in the repo. The folder holds `orbe_wasm.js`, `orbe_wasm_bg.wasm`, `orbe_wasm.d.ts`, `orbe_wasm_bg.wasm.d.ts`, `worker.js`, `package.json`, `LICENSE-MIT`, `LICENSE-APACHE`, `THIRD_PARTY_LICENSES`, `esp32_rev300_rom.elf`, `LICENSE-esp32-rom`, `NOTICE-esp32-rom`, `esp32s3_rev0_rom.elf`, `LICENSE-esp32s3-rom` and `NOTICE-esp32s3-rom`. It needs bash 4.2 or later and rustup with the `wasm32-unknown-unknown` target, which `rust-toolchain.toml` lists.

It also needs the `wasm-bindgen` CLI at the version `Cargo.lock` holds for the `wasm-bindgen` crate, 0.2.129 today. `Cargo.toml` pins the crate with `=`, so a `cargo update` cannot move it away from the CLI. The script uses `WASM_TOOLS_DIR/wasm-bindgen-<version>/bin/wasm-bindgen` when it is there, then a `wasm-bindgen` on `PATH` at that version, and ignores a `PATH` copy at another version with a line that says so. `WASM_TOOLS_DIR` defaults to `${XDG_CACHE_HOME:-$HOME/.cache}/orbe/wasm-tools`. The script installs nothing. Without the CLI it exits 2 and prints the command that installs it where the script looks:

```sh
scripts/install-wasm-bindgen.sh
```

That script downloads the prebuilt CLI. On Linux x86_64, the platform CI runs on, it checks the download's SHA-256; other prebuilts install unchecked. On a platform with no prebuilt CLI it prints the `cargo install` command instead.

Without the target it exits 2 and prints `rustup target add wasm32-unknown-unknown`.

A wasm32 build of `orbe-scene` embeds no catalog and no Blocks, so the package holds none of `parts/` or `blocks/`. A page hands it the parts a Block runs, from a registry. It embeds no chip ROM either. The package ships `esp32_rev300_rom.elf`, the ESP32 ROM, and `esp32s3_rev0_rom.elf`, the ESP32-S3 ROM, beside `worker.js`, each with its licence and notices, such as `LICENSE-esp32-rom` and `NOTICE-esp32-rom`. The Worker reads a ROM only for a Block whose parts need it, so a page loads the ROM of the chip it runs and no other.

### Reproducible

Two builds of one commit write the same bytes, whatever the target directory. The `cargo build` passes `--remap-path-prefix` on that invocation only, so a native build does not inherit the flags. The prefixes are the checkout, `CARGO_HOME`, the sysroot printed by `$RUSTC` or `rustc`, and the target directory when it sits outside the checkout. `CARGO_HOME`, the sysroot and the target directory are each passed as the path that was set and as the physical path. The replacements are `/orbe`, `/cargo`, `/rustc` and `/target`. The shortest prefix comes first, because rustc keeps the last prefix that matches.

The build takes no extra rustflags. The script puts only the remap flags in `CARGO_ENCODED_RUSTFLAGS` for that cargo process, and unsets `RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS` and `CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS` on it. It exits 1 when `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS` or `CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS` is set to a non-empty value, or when `$CARGO_HOME/config`, `$CARGO_HOME/config.toml`, or a `.cargo/config` or `.cargo/config.toml` from the build directory up to the root contains the text `rustflags`. The message names the variable or the file.

### `package.json`

`package.json` names the package `orbe-wasm`. The version is `[workspace.package] version` in the root `Cargo.toml`. `private` is true, so nothing can publish the folder by accident, and `license` is `(MIT OR Apache-2.0) AND Apache-2.0`, the ROM being `Apache-2.0`. `type` is `module`. `main`, `module` and `exports["."]` point at `orbe_wasm.js` and its types. `exports` also maps `./orbe_wasm_bg.wasm` and `./worker.js`. `files` lists the twelve files. `orbe.commit` is `git rev-parse HEAD` when the directory is that checkout, with `-dirty` when `git status --porcelain --untracked-files=normal` lists a change. `ORBE_COMMIT`, when set, is the stamp instead, and must be 40 lowercase hex digits with an optional `-dirty`. Outside a checkout with no `ORBE_COMMIT`, `orbe.commit` is null and the script prints one warning. A consumer that vendors the package should refuse a null commit.

## Load it in a Worker

The package carries its own Worker, `worker.js`, which runs in a browser as a module Worker and in node as a `worker_threads` Worker. A page serves the package folder beside itself and starts it by URL:

```js
const worker = new Worker(new URL("orbe-wasm/worker.js", document.baseURI), { type: "module" });
worker.postMessage({ type: "open", name: "nano-button-led", files: [...files] });
worker.postMessage(JSON.stringify({ id: 1, cmd: "play" }));
worker.onmessage = (event) => draw(JSON.parse(event.data));
```

- The first message is `{ type: "open", name, files }`. `files` is an array of `[path, Uint8Array]` in the layout below, and `name` names the session in each `scene` message and reply.
- In a browser, the Worker posts `{"type": "loading"}` for each piece of `orbe_wasm_bg.wasm` that arrives, before any other message. A page can tell a slow line from a dead one by it, and may ignore it.
- Every later message is one command as the JSON text a viewer sends on the WebSocket, such as `{"id": 1, "cmd": "press", "ref": "@btn1"}`.
- The Worker posts the JSON text of each message the WebSocket sends: one `scene` after the Block opens, a `frame` whenever the circuit shows something new, the session's serial text changed or the scene's network did something new, a `reply` to each command, and `closed` with the reason when the Block does not open. [viewer.md](viewer.md#the-messages) gives each message. `serial`, when a frame has it, is a list with an entry for each port that sent, `{ "ref": "<part>", "port": "<port>", "from": <byte index>, "text": "<UTF-8>" }`, which may add `"replace": true` and `"trimmed": true`. `from` is where `text` starts in that port's text. `text` is at most 4096 UTF-8 bytes. A continuation longer than that is the next unread bytes in this frame and the rest in later frames, with `replace` absent. `replace` is true when `text` is not an append onto bytes already sent at `from`. That is when the port's text was shortened or replaced, including after `open`, or when this frame is the bounded log a viewer that just joined should show. `trimmed` is true when `text` leaves out earlier bytes the session still has. It is absent when `text` starts at the first byte the page should still show. A page holds at most 4096 bytes a port and shows the words "earlier output trimmed" where bytes were left out, when it drops older bytes it was sent or when `trimmed` is true. A frame with no new serial omits `serial`. `network`, when a frame has it, is `{ "from": <line index>, "lines": [{ "t_ps": <time>, "text": "<line>" }] }` with the same `replace` and `trimmed`, at most 256 lines, each as `step` lists it. [viewer.md](viewer.md#the-messages) gives it whole.
- While `play` runs, the Worker ticks every 16 ms of wall time, each tick by the wall time since the last, up to 16 ms, as the session process does. An engine slower than real time can take far longer than 16 ms for one tick. So once a call has run for 16 ms of wall time, it returns at the end of the 1 ms of simulated time it is in. The Worker runs the commands that wait, such as a press, and then the rest of the tick. The tick's frame comes at its end, so the page gets the frames it would get from a tick in one piece. Only what a command in between changed shows sooner, in a frame that leaves the LED currents as they were. A pressed button shows when the call after the press returns. `performance.now` in the Worker is the only clock. `worker.js` paces the ticks by it, and the Rust code reads it only to see that those 16 ms are over, which changes no result.

`packages/viewer`'s `workerSource` speaks this protocol for the viewer, so a page rarely posts these messages itself. A page that has a Block's first `scene` message stored can hand it over with the files, and the viewer draws it before the Worker is ready.

### The files

A path under `parts/<id>/` is a file of the catalog part `id`, the folder a registry record for that part lists. Every other path is the Block's own, from its folder: `block.jsonc`, `scene.jsonc`, the firmware it names, and the rest. The session opens `scene.jsonc` as `orbe open` does in that folder. A Block reads every part from the `parts/` it is handed, and from nothing else, so a part missing there is `part_missing`.

### Without the Worker

`orbe_wasm.js` is `wasm-bindgen --target web` output. Its default export loads `orbe_wasm_bg.wasm` beside it in a browser. In node, pass the bytes:

```js
import { readFileSync } from "node:fs";
import { initSync, Block, Session } from "./orbe_wasm.js";
initSync({ module: readFileSync(new URL("./orbe_wasm_bg.wasm", import.meta.url)) });
```

A bundler that copies `orbe_wasm.js` into one bundle must also emit `orbe_wasm_bg.wasm` and pass its URL to `init({ module_or_path })`, or `init` looks for the file beside the bundle.

## The surface

| JavaScript | What it does |
| --- | --- |
| `new Block()` | An empty set of files. |
| `block.add(path, bytes)` | Adds one file, `string` and `Uint8Array`, in the layout above. |
| `block.builtInsNeeded()` | The name of each file orbe carries that the Block's parts need and this module has not been handed, such as `esp32s3_rev0_rom.elf`. |
| `giveBuiltIn(file, bytes)` | Hands the module that file, read from beside `worker.js`. It throws when the bytes are not that file. `Session.open` on a Block that needs a file it was not handed is refused with the missing blob. |
| `Session.open(name, block)` | Opens the Block's `scene.jsonc` in a session named `name`. Its `scene` message and first `frame` wait in `messages()`. It takes the `Block`, which is freed. |
| `session.command(text)` | Runs one viewer command, given as its JSON text. The `reply`, then the frames for what changed, wait in `messages()`. It posts more than one frame when new serial text is longer than 4096 bytes or more than 256 network lines are new. |
| `session.tick(wallMs)` | One `play` tick, `wallMs` milliseconds of wall time after the last. A playing session advances by that much, up to 16 ms, plus up to 4 ms of time an earlier tick lost, as `orbe play` does in [the viewer](viewer.md), and the tick's frames carry `ratio`, `serial` when text arrived and `network` when the network did something. A tick posts more than one frame when new serial text is longer than 4096 bytes or more than 256 network lines are new. A paused session does not move. It returns `true` when the tick ended. It returns `false` when 16 ms of wall time were over first, with a frame only when a switch moved. The next call then runs the rest of that tick and no more, and its `wallMs` counts for the tick after. |
| `session.playing()` | Whether `play` runs, so the caller keeps ticking. |
| `session.messages()` | The JSON text of each message since the last call, in order. |
| `tickMs()` | The tick, 16 ms. |
| `partScene(id, block)` | The JSON text of the `scene` message of the catalog part `id` drawn on its own, with no session: one instance named `id` with each `-` written `_`, no `circuit_hash` and no channels. `block` holds the part's files and those of every part it is built from, at `parts/<id>/<path>`. It reads the part as far as its children, params and layout, and checks no param, firmware or ground, so a board with no firmware draws. Each param the part requires and gives no default takes its `example`, so a resistor shows its bands. It throws the findings when a part is missing or does not parse. A part's page draws the part with it. |
| `sceneParts(block)` | The JSON text of each part the Block's `scene.jsonc` places, in the file's order. Each part is `{ref, part, press, values}`. A number is `{name, amount, unit}` with `amount` in the param's SI unit, and a duration is seconds. A choice is `{name, text}`. A file is `{name, file}`, the path as written, and the file need not be there. `press` is true when that part's own file has a press input. `block` holds the Block's files and each catalog part's `part.jsonc` at `parts/<id>/part.jsonc`. It takes the `Block`, which is freed. It throws the findings when the scene does not parse or a written value is one the reader refuses. |
| `sheetParts(block)` | The JSON text `{parts, jumpers}`, the same two lists `orbe sheet --json` gives for the Block. Each entry of `parts` is one row of the parts list, with its count, title, values, a resistor's `bands`, its shop links and, for a part with none, the words to `search` for. A link's `shows` is the value its page opens at when the row needs another. Each entry of `jumpers` is `{qty, ends}`, with `ends` such as `["pin", "socket"]`, or none for wires from a part's own lead or terminal. `block` holds the Block's files and every file of the parts it uses, and the files `builtInsNeeded` names must be handed over first. It takes the `Block`, which is freed. It throws the findings when the scene does not check. A Block's page lists what to buy with it. |
| `partText(record)` | The JSON text `{params, ratings}` of what `orbe part` prints for a part, given its registry record's JSON text: each param's sentence, such as ``true or false, false by default, and `set` changes it while a session runs``, and what follows each rating's value, such as `, peak`, or an empty string, in the record's order. It reads a record of any part format, so an older release's record reads too. It throws when the record's `params` or `ratings` do not read. A part's page shows its settings and ratings with it. |

A viewer sends only `press`, `release`, `set`, `play` and `pause`, each parsed by the CLI's own command table. `set` is `{"id": 1, "cmd": "set", "quantity": "light", "value": 50}`, or `{"id": 2, "cmd": "set", "ref": "@pot1.position", "value": 0.8}` for a part's live param. `press` may carry `x` and `y`, a point on a touch controller, as `orbe press @tp 180 90` does. It lands where a CLI `set` lands, and the next frame's `world` reads the new value, as [viewer.md](viewer.md) says. Each object holds memory inside the module until `free()` or the garbage collector frees it.

## Errors

`Session.open` throws an `Error` whose message is the refusal as `orbe open` prints it, such as `scene.jsonc:9:23: error[part_missing]: part `led-5mm` is not in the catalog this Block reads`, with the hint `the catalog has no part named `led-5mm``. `worker.js` posts that message as the `reason` of a `closed` message. A command the session refuses is not thrown: its `reply` carries `ok: false` and the error, as `orbe <command> --json` prints it. A command no viewer sends, or text that is not JSON, gets a `usage` error. `partScene`, `sceneParts` and `sheetParts` throw an `Error` whose message lists each finding as `orbe check` prints it. `partText` throws an `Error` that names `params` or `ratings` and says why it does not read. A call on a freed object throws `null pointer passed to rust`.

## Tests

`packages/wasm/tests/session.rs` runs the session natively in `scripts/check.sh fast`. It opens nano-button-led from its files and every catalog part, checks the `scene` then the first `frame`, plays in 16 ms ticks, presses `@btn1` until D13 is high and `@led1` carries over 5 mA, presses in the middle of a tick that takes longer than 16 ms, pauses, and checks that a paused session does not move and that `step` is refused. A Block without `led-5mm` is refused with the text `orbe open` prints. It also draws nano-board on its own with its children and no channel, and refuses it with `part_missing` when `led-0603` is gone. It checks that `sheetParts` gives the rows and jumper wires of `orbe sheet`. `packages/wasm/tests/part_text.rs` checks that `partText` gives the sentences `orbe part` prints for hc-sr501 and hc-sr04, the rating notes of led-5mm and thermistor-ntc-10k, and reads a record written before `bool`, `min`, `max` and `step`. `scripts/check.sh fast` also runs clippy on `orbe-wasm` for `wasm32-unknown-unknown`.

`scripts/check-wasm.sh [SCRATCH_DIR]` is a step of `scripts/check.sh full` and `engine-wasm`. It needs what `scripts/wasm.sh` needs and node 24 or later. It installs nothing. It removes its default `SCRATCH_DIR`, `.scratch/wasm/check`, when it passes. A `SCRATCH_DIR` the caller names keeps the package in `pkg` and the registry in `registry`.

- It builds the package, then builds it again with a fresh target directory, and fails unless both folders hold the same bytes.
- It checks `package.json`: the name, the version, `private`, the licence, `files`, each `exports` target, and a commit stamp when the directory is the checkout.
- It checks that `orbe_wasm.d.ts` types `Block.add`, `Session.open`, `command`, `tick`, `playing`, `messages`, `tickMs`, `sceneParts`, `sheetParts` and `partText` as the table above does.
- It rejects the package when a file holds a host path. A file fails when it contains `$HOME/`, unless `HOME` is `/` or one of `/orbe`, `/cargo`, `/rustc` and `/target`, or a remapped host prefix with a trailing `/`. A match is a leak only when it starts a path: walking back from it over `/` bytes reaches the start of the file or a byte outside `[A-Za-z0-9._/-]`. A host path glued on after other path characters, such as `abc/home/u/x`, is a known miss. Before the build, a fixture that only names replacements must pass under `HOME` of each replacement, and a fixture that holds `/probe-home/secret` must fail under `HOME` of `/probe-home`.
- It builds this repo's registry with `orbe-registry`'s tool, and runs `packages/wasm/tests/worker.mjs` on the package and that registry.

`worker.mjs` loads each Block with the viewer's registry client, `packages/viewer/src/registry.ts`, which checks every size and hash as [registry.md](registry.md#verify-what-you-fetch) says, and opens it in the package's `worker.js` in a node worker thread, as a page does. nano-button-led and uno-button-led must open with D13, `@led1` and `@btn1` named, play to 100 ms with D13 low and `@led1` dark, light `@led1` past 5 mA with D13 high once `@btn1` is pressed, go dark once it is released, answer `pause`, and refuse `step` as `usage`. The Uno's `@uno.led_l` must light with `@led1`. nano-led-fade must show D9 both high and low while it plays to 1.5 s, and `@led1`'s mean current over 1.2 s to 1.5 s must be over 1 mA and over twice its mean over 20 ms to 300 ms. nano-button-led without `led-5mm` must post `closed` with the `part_missing` refusal. Last, it opens nano-button-led in a worker thread of its own, plays it, ticks 16 ms at a time as fast as the thread runs, and prints the wall time of one simulated second, three times.

The page's headed check, `scripts/check-block.sh`, runs one Block per runtime from a registry in Chromium. [viewer.md](viewer.md#run-a-block-in-the-page) describes it. `scripts/check.sh web` runs it.

## Speed

```sh
scripts/check-speed.sh [--profile BLOCK] [PKG_DIR REGISTRY_DIR]
```

It reports how fast every AVR Block in the registry plays in a browser. It is a report and holds no Block to a bar. CI's `block speed` job holds each Block to its floor, from its session on the CI runner, as [decisions.md](decisions.md#speed-dec-16-2026) says. A Block on an ESP32 or an ESP32-S3 is not timed here. With no directories it builds the package and the registry under `.scratch/speed` and removes them after. It needs node 24 or later, the repo's Node dependencies, and the Chromium Playwright expects under `~/.cache/ms-playwright` or the binary in `ORBE_CHROMIUM`, as `scripts/check-viewer-e2e.sh` does. It installs nothing.

`packages/wasm/tests/speed.mjs` serves the package and a test page from `packages/wasm/tests/speed`, loads each Block with the viewer's registry client, and opens a fresh page in headless Chromium for each run. A run opens the Block in the package's own `worker.js` in a dedicated Worker, plays it, and times the wall clock from the first `frame` at or past 200 ms of simulated time to the first at or past 2.2 s, or until 2 s of wall time have passed, so a Block far below real time still reports. It fails only when a run does, such as when the session leaves `playing`.

`worker.js` paces `play` by the wall clock, so on its own it never runs faster than real time. A timed run loads `packages/wasm/tests/speed/clock.js` first. That clock runs each timer on the next task and moves `performance.now` on by the timer's delay, so the ticks run back to back and each is still a full 16 ms tick. It stands still while a tick runs, so every tick runs in one piece. The Worker's work per tick is what a page gets, `tick`, `messages` and a `frame` posted to the page.

Each run also times the wall clock from starting the Worker to the first picture. For a Block with a screen that is the first playing `frame` whose glass reports `lit: true` under the engine's display rule, and for a Block with no screen the first playing `frame`.

Every AVR Block runs 5 times, interleaved, so run 1 of every Block comes before any run 2. The report prints, for each Block, the median, min and max wall milliseconds per simulated second, the real-time factor at the median, 1000 divided by the median, and the first-picture times.

`--profile BLOCK` instead runs BLOCK once on the page's main thread under Chrome's 4x CPU throttle with Chrome's sampling profiler at 100 µs over the timed span, and prints the 15 functions with the most self time, as a share of the samples. Chrome's CPU throttle reaches only a page, not a Worker, so this run imports the same `worker.js` on the main thread. There, `self` is replaced with an object that hands the page each message `worker.js` posts. Wasm functions carry their Rust names, so the profile names engine code such as `<orbe_microchip::cpu::Cpu>::run`.
