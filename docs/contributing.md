# Contributing

You need Rust (pinned in `rust-toolchain.toml`), Node 24 and pnpm, and what the check you run needs. The header of [`scripts/check.sh`](../scripts/check.sh) lists that for each tier.

```sh
pnpm install --frozen-lockfile
pnpm --filter @orbe/viewer-page build
scripts/queue.sh cargo install --locked --path apps/orbe
scripts/check.sh lint
```

Before a push, run `scripts/check.sh lint` and the tests of the crates you changed, such as `scripts/queue.sh cargo nextest run -p orbe-scene`. CI runs the whole suite.

`cargo install` puts `orbe` on `PATH`. An `orbe` built without the viewer page still runs every headless command, and `orbe show` then says how to build the page. `ORBE_REGISTRY` replaces the registry URL template, which is how a test points `orbe add` at a registry built from this tree. `orbe add`, `orbe search`, `orbe part`, `orbe blocks`, `orbe outdated` and `orbe update` need curl. The header of `scripts/check.sh` says what each tier runs, and the header of [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) says what CI runs, and when.

## Folders

| Folder | What it holds |
| --- | --- |
| [`apps/orbe`](../apps/orbe/) | The `orbe` CLI in Rust. `orbe` is the binary. |
| [`apps/viewer`](../apps/viewer/) | The page `orbe show` serves. |
| [`apps/home`](../apps/home/) | The home page of orbefab.com. See [`docs/site.md`](site.md#the-home-page). |
| [`apps/site`](../apps/site/) | The site at orbefab.com/orbe: the parts catalog, the Blocks live in 3D, and the registry. See [`docs/site.md`](site.md). |
| [`packages/scene`](../packages/scene/) | `orbe-scene` reads and checks scenes and part files and turns them into a netlist. |
| [`packages/session`](../packages/session/) | `orbe-session` is a live session. |
| [`packages/render`](../packages/render/) | `orbe-render` draws a scene as the viewer shows it, on the CPU, into a PNG, for `orbe render`, `orbe draw` and `orbe sheet --pictures`. Only `orbe` uses it, so the site's WASM never holds it, and `scripts/core-deps.sh` fails when another crate depends on it. |
| [`packages/wasm`](../packages/wasm/) | `orbe-wasm` runs a Block live in a browser Web Worker. See [`docs/wasm.md`](wasm.md). |
| [`packages/registry`](../packages/registry/) | `orbe-registry` builds a registry of parts and Blocks for `orbe registry build`. [`docs/registry.md`](registry.md) is the contract a client reads it by. |
| [`packages/engine`](../packages/engine/) | The simulation engine in Rust: the netlist and run folder, the circuit solver, and its test circuits and firmware. See [`docs/engine`](engine/README.md). |
| [`packages/cores`](../packages/cores/) | Instruction-set cores. `xtensa` runs the ESP32 and ESP32-S3 cores, and `avr` runs the AVR instruction set. A core never names a vendor's registers. |
| [`packages/socs`](../packages/socs/) | Chips around a core. `espressif` is the ESP32-S3 and `microchip` is the ATmega328P. A chip never decodes a CPU's instructions. |
| [`packages/scratch`](../packages/scratch/) | `orbe-scratch`, the temp folder the tests use. It is removed when it drops, even when a test panics, and folders a test locked are opened first. It also holds one read-only copy of `parts/` per test run, which test projects hard-link to, so no test can change the checkout. |
| [`packages/viewer`](../packages/viewer/) | The 3D scene viewer, in React and three.js. |
| [`packages/brand`](../packages/brand/README.md) | The Orbefab brand: the logo, the colours, the type and the rules for them, with the header, the footer and the message card its pages share. |
| [`packages/asset-step`](../packages/asset-step/) | Imports each part's 3D model and checks it against the part's pins. |
| [`packages/cad`](../packages/cad/) | Helpers for part models. A part's `model.py` uses build123d and these helpers. |
| [`parts/`](../parts/) | The parts catalog. Each folder is one real part: `part.jsonc`, `model.py` when the model is built here, its 3D model and `asset.json`. |
| [`blocks/`](../blocks/) | Blocks: working example circuits, each with its scene, firmware and tests. `orbe add <block>` installs one into a project. |
| [`registry.jsonc`](../registry.jsonc) | Names the official registry, `@orbefab`, that `orbe registry build .` builds from `parts/` and `blocks/`. |
| [`scripts/`](../scripts/) | The checks. `check.sh` runs them in tiers, and its header says what each tier runs. `scripts/check-assets.sh`, which the Release workflow runs, `scripts/check-release.sh`, which runs on a release archive, and `scripts/diff-esp32s3.sh`, a by-hand pre-release differential check of stock ESP32-S3 apps against Espressif's QEMU on Linux, are in no tier. `scripts/release-build.sh` builds a release binary with the viewer, and `scripts/install.sh` is the install script the site serves. `scripts/check-release.sh` checks that archive's sha256, installs it with `scripts/install.sh --tarball` and refuses a wrong checksum, and runs a newcomer's first commands on the installed `orbe`, including the viewer page, its session socket and one part model. The Release workflow runs it on each target, then runs every Block's tests with the installed binary, and attests each archive's build, so `gh attestation verify <archive> --repo orbefab/orbe` shows that it built that archive from its tag. `scripts/model.sh` builds a part's model. Run `scripts/bless.sh` after changing a viewer message type, to rewrite the viewer's `protocol.ts`. `scripts/registry.sh` builds the registry the next release serves, the working tree published onto the catalog the site stores. `scripts/next-version.sh` lists what changed since the last tag, and `scripts/release-checks.sh` prints which by-hand checks the release needs. [`.agents/skills/release/SKILL.md`](../.agents/skills/release/SKILL.md) is the order for cutting a release. |
| [`skills/orbe`](../skills/orbe/SKILL.md) | The stub an agent installs. |
| [`docs/`](./) | Finalized docs: [`decisions.md`](decisions.md), [`viewer.md`](viewer.md), [`registry.md`](registry.md), [`wasm.md`](wasm.md), [`site.md`](site.md), [`engine/`](engine/README.md). |

## Unlaunched features

A release tag ships everything on main, so a feature that takes more than one PR lands where nothing a user runs reaches it. Its new keys or file shape, or an engine kind a part may name, stay behind the preview gate, the `preview` feature of `orbe-scene`. A default build refuses such a file as a release does. Build with the gate open to try one:

```sh
scripts/queue.sh cargo build -p orbe --features preview
```

That `orbe --version` ends in `(preview)`, and `scripts/release-build.sh` refuses to ship it. Only `--features` opens the gate. `scripts/check.sh lint` fails on a `Cargo.toml` that turns it on, and runs clippy both ways. `scripts/check.sh rust` runs the tests of `orbe-scene`, `orbe-registry` and [`apps/orbe/tests/preview.rs`](../apps/orbe/tests/preview.rs) again with the gate open. A test of the default refusal takes `#[cfg(not(feature = "preview"))]`, and a test of the opened path `#[cfg(feature = "preview")]`.

A part or Block that needs the gate may land before its launch when `unlaunched` in [`registry.jsonc`](../registry.jsonc) names it. A default build leaves it out of the registry, the tests of the whole catalog cover it only with the gate open, and `scripts/unlaunched.sh` lists it for a script that runs every Block.

[`packages/scene/src/preview.rs`](../packages/scene/src/preview.rs) lists what the gate opens. Each entry has a test in `apps/orbe/tests/preview.rs` that opens a scene using it and runs that scene through `orbe test`, with a test that the default build refuses the same scene. The launch PR reads the keys in every build, or moves the kind into `SCREEN_KINDS`, takes it out of `preview.rs` and its ids out of `unlaunched`, drops the refusal test and the `cfg` on the run, and lands the parts, Blocks, site sections, skill text and README lines with it.

Pull requests are welcome. Before you open one, run the checks [`AGENTS.md`](../AGENTS.md) names for what you changed.
