---
name: write-block
description: Add or change a Block under blocks/, its block.jsonc, scene.jsonc, firmware/ sketch, image, licences, tests, README and version, and check it before it merges. Use it for any Block file. Not for a part's own files (write-part) or engine models (engine-model).
metadata:
  internal: "true"
---

# write-block

A Block is a starter project that `orbe add <id>` installs into an empty folder. [docs/decisions.md](../../../docs/decisions.md#blocks-nov-8-2026) holds the decisions behind it, and [docs/registry.md](../../../docs/registry.md) the record it publishes. `blocks/nano-button-led`, `blocks/nano-oled` and `blocks/devkitc-gy-bmp280` are good models.

## What a Block holds

| File | What it does |
| --- | --- |
| `block.jsonc` | The catalog card, with exactly the keys `format`, `block`, `version`, `title`, `summary`, `board`, `tags` and `license`, since the registry build refuses any other. `block` is the folder's name. It stays behind on install. |
| `scene.jsonc` | The circuit. It holds exactly one part of the `board` type, which the catalog card names, and names the image under `build/`. |
| `firmware/<name>/<name>.ino` | The sketch, under MIT OR Apache-2.0. |
| `build/` | The image, at the path `arduino-cli compile --output-dir build` writes, so a user's own rebuild overwrites it in place. A Nano or Uno runs `build/<name>.ino.hex` through `firmware`. An ESP32-S3 DevKitC-1 runs `build/<name>.ino.bin` through `app` and `build/<name>.ino.partitions.bin` through `partitions`. An ESP32-DevKitC V4 runs those two and `build/<name>.ino.bootloader.bin` through `bootloader`. |
| `firmware/LICENSE-*` | One file per licence the image carries. |
| `firmware/NOTICE` | How the image was built, each library with its version, source archive and SHA-256, which `LICENSE-*` file holds which licence, and the licence of every Block file. |
| `tests/<name>.test` | One test file, since the Block tests expect `orbe test` to report `1 passed`. `orbe skills get testing` gives its syntax. |
| `README.md` | A title, then the wiring, the sketch and its libraries, and what to check on the real parts, since a shop's part may differ from ours. Start from the parts' notes marked `"look": true`. It lands in the user's project, and other details belong in scene comments and `NOTICE`. A test holds it to 600 characters. It gives the `arduino-cli compile` line that rebuilds `build/` in an installed project in a `sh` code block, which the README length check leaves out, as [docs/engine/toolchains.md](../../../docs/engine/toolchains.md) gives it. A Block that differs from a common shortcut adds a shortcut note of at most two sentences. It gives the shortcut, the warning orbe gives for it, and when it tends to fail. |

A Block has no `parts/` folder. It reads the `parts/` beside `blocks/`, so it always runs the parts of its own commit, and the scene reader refuses a Block that holds `parts`.

## Build it in spec

A Block is a proven starting point for the maker. Use the in-spec fix when it is free or small, and name the common shortcut in the README. Carry a margin warning only when the fix is large, and never accept a damage warning. Carry one only as the [Block rule](../../../docs/decisions.md#blocks-nov-8-2026) allows. [Outside the guarantee](../../../docs/decisions.md#outside-the-guarantee-dec-16-2026) defines free, small and large. When the fix part is not in the catalog yet, add it in the Block's launch PR, and do not ship the shortcut meanwhile.

## How it looks

People build from the picture, so each wire has to be easy to follow.

- Give every wire a colour, and put its end in a row where no other wire hides it.
- Set a module beside the board, with one wire a pin in the order of the module's pins, so no wire runs across a board.
- Look at it with `orbe render`, once with `--view top` and once at an angle. From above a tall part hides names, and at an angle wires hide holes.
- Tests in `orbe`, `orbe-session`, `orbe-scene` and `orbe-render` quote Blocks' holes and pictures. After you move a wire, search `apps` and `packages` for the Block's id and run the tests that name it.

## Firmware

Build an image with the script or toolchain its board family's doc in `docs/engine/` names, and write it down in `firmware/NOTICE`. [docs/engine/toolchains.md](../../../docs/engine/toolchains.md) pins the versions, and `scripts/check-toolchains.sh` fails a NOTICE that names others.

## Licences

- `block.jsonc` `license` starts with `(MIT OR Apache-2.0)`, then names each licence the `firmware/LICENSE-*` files carry, once. A missing or extra term fails the Block tests.
- `license_file_spdx` in `packages/scene/tests/blocks.rs` maps each `LICENSE-*` file name to its SPDX id. A new file name needs a row there, or the test fails naming that file.
- A library the image links gets its `LICENSE-*` file and a paragraph in `NOTICE`. A library whose headers the sketch only compiles against is named in `NOTICE` with no `LICENSE-*` file.
- `LICENSE-runtime` and `LICENSE-libc` on an AVR Block are byte-identical to the copies in `packages/engine/tests/firmware/sketch/`. Take the text of `LICENSE-gcc-exception` and the other platform licences from a Block on the same board, since that board links the same runtime.
- No Block file carries its own `SPDX-License-Identifier:` line, since the registry gives every file of a Block the Block's expression.

## Tests

The test drives the circuit and asserts what a user would see, because a test that reads only what the sketch prints passes on a broken circuit. Assert readings such as `@led1 lit`, `@nano.D13 high`, `@servo.angle > 60deg`, `@oled.display.screen shows tests/hello.screen` or a sensor reading. A Block's build verdict, which `orbe test` prints last, holds no problem, and an `expect` reads every part that can be read. A test that provokes a warning on purpose names it with `expect warning <code> @<pin>`, with the rule after a code that has rules, and says why in a comment, as `blocks/nano-lcd-st7789/tests/hello.test` does. Bound the reading a damage warning fires on there, so a worse one still fails. A build choice the Block keeps is accepted on its scene part with the reason, as `blocks/devkitc-gy-bmp280/scene.jsonc` does. `expect no diagnostics` is optional. A Block that carries a margin warning says in a scene comment why the fix is large.

A Block finishes its own tests inside the step limits on the CI runner, or it does not ship. A slow Block gets a lighter test, not heavy code.

CI's `block speed` job holds each Block's session to its floor in `scripts/block-speed-floors`. A new Block has none yet, so the job passes it as `no floor`. Set its floor before the release, from three or more runs of the `block timing` workflow on the code that ships, as the header of `scripts/block-speed-floors` says. A release refuses a Block with no floor.

## Versions

A Block whose files change, its image included, or whose scene runs a part at a new version, needs a `version` no release has published. A record names its parts' versions. The publish check refuses a published version with other files or other part versions. A Block already raised since the last release keeps its new version. A new version needs the orbe of the release that publishes it, or a newer one a part it runs needs. Leave `apps/site/pictures` alone. The release draws the pictures from main before the tag. A Block launches when its own work is done, in its launch PR, like any feature.

## Check loop

From the repo root, with `<id>` the Block:

```sh
scripts/queue.sh cargo nextest run -p orbe-scene blocks::   # layout, card, image paths, NOTICE, licences
scripts/queue.sh cargo build -p orbe -p orbe-registry --locked
orbe=$PWD/target/debug/orbe repo=$PWD
$orbe test -v blocks/<id>                                        # `1 passed, 0 failed`, then the build verdict
$orbe check blocks/<id>/scene.jsonc                              # prints no warning
rm -rf .scratch/registry && target/debug/registry . .scratch/registry
cd "$(mktemp -d)"                                                # outside the repo, or add finds the repo
ORBE_REGISTRY="file://$repo/.scratch/registry/{name}.json" $orbe add <id>
$orbe check scene.jsonc && $orbe test
```

`scripts/queue.sh cargo nextest run -p orbe block::` installs every Block the same way. After a firmware change, run `sketches.sh` again and check that `git status` shows no other image changed. CI plays one Block per runtime in the browser.

A clean run does not prove

- that the image matches the sketch. The tests read the committed image and never compile.
- that the circuit works, when the test asserts only text the firmware prints about itself.
- that the breadboard looks right. No lint rule judges how a wire runs, so look at it as [How it looks](#how-it-looks) says.

## Habits

- Count the README's sentences before you commit, since no test counts them. READMEs have drifted to five and been cut back.
- Derive the licence set from what the image links, not from a Block you copied. Whole sweeps have added a missing GCC runtime exception and dropped a library notice that the image did not hold.
- When a part changes version, raise every Block whose scene runs it in the same change. Changed parts have shipped with their Blocks left behind, and the fix took another round.
