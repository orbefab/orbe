---
name: write-part
description: Add or fix a catalog part in parts/, with its part.jsonc values, ratings and text such as summary and not_simulated notes, a simpler stand-in inside a board, its model.py, version and site listing. Use before editing parts/, registry.jsonc or apps/site/src/sections.ts. Not for Blocks (write-block) or engine kinds and chip models (engine-model).
metadata:
  internal: "true"
---

# Write a part

A part is one real object in `parts/<id>/`. Agents read its card through `orbe part <id>` and trust every number on it, so a value that does not match its sheet gives them a wrong answer that no error flags.

## The folder

| File | What it is |
| --- | --- |
| `part.jsonc` | The part file. [docs/registry.md](../../../docs/registry.md) has the record and the [part formats](../../../docs/registry.md#part-formats). [docs/engine/netlist.md](../../../docs/engine/netlist.md) has each engine `kind`'s fields and ratings. |
| `model.py` | The 3D model script, in build123d with the helpers in `packages/cad`. |
| `<id>.glb`, `<id>.anchors.json`, `asset.json` | Written by `scripts/model.sh <id>`. A hand edit breaks the hashes in `asset.json`, which the tests compare. |

Every other file in the folder is published. A file every copy of a chip needs, such as a ROM, ships inside orbe instead, and a file only an example uses stays out. `model.py`, `asset.json` and build output are not published.

The fields of `part.jsonc` hold these.

- `format` names the shape of the file. It changes only when that shape changes. A new part or a new version needs the orbe of the release that publishes it, so an older orbe keeps the version it has or is told to update.
- `part`, `version`, `title`, `summary`, `tags` and `license` make the catalog row. `real` names the maker, part number and datasheet, or `"generic": true` with a representative part.
- `docs` maps each sheet's name, with its revision, to a URL or `null`. `buy` gives a seller, a URL and the date the link was checked.
- `pins` maps each pin name to its lead numbers. The 3D model's anchors use the same numbers.
- `model` is the engine `kind` and its values. Every `{ "value", "unit" }` carries a `source`, which is `"user"`, `{ "datasheet": { "doc", "at", "basis" } }`, `{ "closed_form": { "note" } }` for arithmetic on sheet values, or `{ "estimate": { "note" } }` for a value the sheet does not give.
- `ratings` sits inside `model`. `readings`, `view`, `joints` and `params` say what a session reads and draws.
- `parts`, `wires`, `layout` and `uses` build a part from others, such as a board. `uses` names each child's version.
- `not_simulated` lists `{ "what", "why" }`, and `pins` when the gap is on certain pins. Add `"look": true` to a note the maker must check on the real part before wiring it, such as a header whose order differs between makers.
- `marks` lists what the eye sees on a part that goes in one way round and whose legs look alike, such as `{ "what": "stripe", "pin": "cathode" }`, or `{ "what": "notch", "toward": [-1, 0, 0] }` for a mark that faces a way in the part's own frame. `orbe sheet` turns it into the way the part faces on the board. `{ "what": "UART", "socket": "j2" }` is the name printed beside one of several sockets, by its name in `parts`. A longer leg or a lone socket needs no mark, since the model shows it. A part that hangs on its own wires takes one by each pin, such as the wire's colour. Cite where each comes from in a comment, and leave out what no source says, since `orbe facts` then says it does not know.
- `load` on a board says what loads its program, `fqbn` for arduino-cli, `arduino_ide` for the IDE's board menu, and `if_it_fails`.
- A breadboard's `holes.rails` maps each rail's row to `+` or `-`.

Copy the shape of a close part, such as `led-5mm` for a simple one, `dht22` for a sensor with two models, `relay-module-1ch` for a module, `nano-board` for a board.

## The check loop

Build the binary once with `scripts/queue.sh cargo build -p orbe`. `orbe` below is `target/debug/orbe`.

```sh
scripts/model.sh <id>                                             # after any change to model.py
scripts/queue.sh cargo nextest run -p orbe-scene -p orbe-registry # the reader, the cards, the models, the repo registry
orbe test blocks/<block>                                          # each Block that places the part, from the repo root
cargo run -p orbe-registry --bin registry . <out>
ORBE_REGISTRY=file://$PWD/<out>/{name}.json orbe part <id> --sources  # the card with each basis; the path must be absolute
scripts/registry.sh <out2>                                        # a published part changed without a new version
```

Find the Blocks with `grep -l '"<id>"' parts/*/part.jsonc blocks/*/scene.jsonc`, then the same for each board it finds.

A clean run does not prove these things.

- No check compares a value with its sheet. Open each cited page and compare each number.
- A Block test checks a few points. A fit can pass at 10 and 40 °C and still be far off at the ends of the sheet's range. Compare the curve with the sheet's table across the whole range.
- The asset step checks seating, leads and node names. A body with pin 1 at the wrong corner, or the wrong size, passes.
- `scripts/registry.sh` compares with the catalog of the newest published release only. A version raised since that release takes further edits without another raise.

## Values and ratings

- Each value cites the document, its revision, and the table, figure or page in `at`. A fit names the points it went through. A closed form shows its arithmetic in `note`. A value cited without that is impossible to check.
- A value the sheet does not give is an estimate. Its `source` says what it rests on, and the card marks it "est.".
- A breadboard states the capacitance each strip adds in `holes.wiring`, with its basis, because the edge check adds it to every net that reaches the strip. A scene wire is not a part. Its kind's allowance and basis sit in `packages/scene/src/wiring.rs`, and the site's wire card shows them.
- A chip states each pin's capacitance in `model.pin_capacitance`, from its sheet's typical value, or its maximum with `"basis": "max"` where the sheet gives only that, because the edge check counts it on every line the pin is on. A chip whose sheet gives none leaves it out and counts the check's 10 pF.
- A rating is the sheet's absolute maximum, because a warning tells the agent the real part could be damaged. When the sheet has none, the largest load it characterizes may stand in, with `"characterized": true`, and the warning then says so instead of calling it a rating. When the sheet gives neither, the rating is `null`, which means unrated. Never invent a round number, because the warning prints it as the sheet's limit.
- A transistor's `ratings` state a voltage limit for each pair of its pins, collector to emitter, collector to base and emitter to base, or drain to source, gate to source and drain to gate. Write `null` for a pair the sheet gives none for. `orbe check` refuses a transistor that leaves a pair out.
- Where a margin warning reads a limit, the part also states the typical value orbe runs. Take it, in order, from the sheet's typical value, its graph, a bench measurement named on the card, or the midpoint of the guaranteed limits marked as an estimate. A bench measurement is its own source kind, with its setup and date, and the card does not mark it "est.". The guaranteed range drives the margin warning, and the absolute maximum drives the damage warning. It goes in `typical` beside the limit, as [netlist.md](../../../docs/engine/netlist.md#typical-switch-points) gives it for `input_threshold`, and `ratings.supply_min` takes one the same way. The card's `margin` gives the fix, its size, the fix part, the odds with their `source` and the first sign of trouble, for each margin warning the part gives.
- A module with no chip, op-amp, sensor or regulator in it is judged for a missing or reversed supply by its own pin names. Name them `VCC`, `VDD`, `VIN`, `5V` or `3V3`, and `GND` or `VSS`, because orbe stays quiet on any other name. `packages/scene/tests/power_wires.rs` holds each catalog part with a supply pin, so add yours there.
- Read the conditions on a limit. A supply minimum often holds only at a lower clock, and a power maximum only up to some temperature. Use the limit at the part's own clock and range, or say what is left out in `not_simulated`, since the warning fires against the one number you write.
- A sustained rating's `tau` comes from this part's own sheet, such as its thermal time constant or a test pulse, and never from another part, because the filter stands for how fast this body heats. A rating with no `basis` takes its kind's, and for power that is a 10.2 ms mean made for a load a PWM pin switches. It fits a battery or a thermal sensor no better than a borrowed figure does.
- Parts that share an engine model, such as two packages of one chip, each hold a copy of its values. Change them together, because a test fails when the copies differ.
- A part accepts, with `accept`, only a warning about its own internal design that no wiring can change, and its card shows it. The build verdict shows it as one marked line and still reads clean. A module whose vendor rates a supply its inner chip's sheet forbids states the vendor rating on its card and accepts nothing.

## A simpler part inside a board

Inside a board or module is detail with no bar. Its header pins, connectors and terminals are held readings. A simpler stand-in inside a board, or a part left out, is not a new model of a part kind, so the model gate in [docs/decisions.md](../../../docs/decisions.md#accuracy-dec-16-2026) does not apply. It keeps every held reading within the bar that [docs/engine/bars.md](../../../docs/engine/bars.md) gives. The card says in one `not_simulated` sentence what stands in for what. The checks that are never skipped, power-on, inrush and a load step on a rail, stay with the board.

## Text

- `summary` is the search line and the first thing `orbe part` prints. It says what the part is and the behaviour an agent needs that the pins do not show, timing quirks included, such as a sensor that returns the reading it took at the read before. A listed part's summary holds at most 30 words and 200 characters, and a test checks it.
- Each `not_simulated` note is one short sentence, at most 160 characters, about what the real part does that the simulation leaves out or stands in for, because `orbe part` prints each one whole. Where a value came from belongs in its `source`, not here.
- JSONC comments are published with the file, so keep them to what a reader of the part needs.

## Versions and listing

- Once a release has published a version, any change to the folder takes a new version, because the catalog keeps serving those bytes. So does every part whose `uses` names it, and every Block whose scene places it or a board that holds it. `orbe registry build` fails when a `uses` names a version the tree lacks. The publish check names the file to raise and refuses a published version with other files or other dependencies.
- When a new version corrects a value, `notices` in `registry.jsonc` takes a sentence for each published version that had it wrong, with the old number and the right one, as `"led-5mm@0.3.4": "…"`. A test that passed on the wrong value may now fail, and this is how its maker learns why.
- A part people pick goes in `PART_SECTION_BY_ID` in `apps/site/src/sections.ts`. `pnpm --filter @orbe/site test` fails on a listed part with no section. A part that only sits inside a board, such as an SMD chip or a 0603 resistor, goes in `unlisted` in `registry.jsonc` instead, so search does not offer a part nobody places alone. Hiding or showing a part needs no new version.
- Leave `apps/site/pictures` alone. The release draws them from main before the tag.

## The 3D model

- Build only with `scripts/model.sh <id>`, since running `model.py` alone writes nothing the checks accept. Rebuild only the parts you changed, so other parts keep their bytes. It runs `model.py` in `packages/cad/.venv`, checks the result, and writes the GLB, the anchors and `asset.json` only when every check passes. CI never builds a model, so commit what it writes. It never installs. When it stops, it prints the command it needs, such as `uv sync --project packages/cad --frozen` or `pnpm install --frozen-lockfile`. [A part's 3D model](../../../docs/registry.md#a-parts-3d-model) lists the checks.
- Reuse `packages/cad` before drawing by hand, so shared outlines stay the same in every part. `tht`, `ic`, `chip` and `header` hold the common bodies and leads, `color` the finishes, `mark` printed text, and `glb.write` the export. A colour is a `color` surface such as `plastic("#EEEDE6")`, given with `paint`. A bare tuple is refused.
- Print a board's names with `mark.lines`, a chip's with `ic.label`, and the joints at a header with `header.solder`. Take each name and its place from the maker's drawing or two photos, and leave out one you can't place.
- Draw in the part frame, in mm with +Z up and the seating plane at z = 0. Only the leads go below z = 0, because a body below it would sink into the board, and the seating check fails it.
- Write one `glb.Anchor` per lead in `pins`, numbered from 1, at the lead's tip, with `kind` `leg`, `socket` or `pad`. The viewer seats and wires the part by these tips. Name each node that `view` and `joints` name, since the merge drops every other name.
- Take sizes from the sheet's drawing and mark a guessed size `# verify`. Put lead 1 where the drawing puts it, and say in the docstring which lead sits on which side. The checks cannot see a mirrored part.
- Look at the result before you commit, since no check sees the shape. In a scratch folder, copy the part to `parts/<id>/`, write a `scene.jsonc` that places it and names a ground, then `orbe open --headed`. Compare it with the drawing from the top and the side. An `orbe` built without the viewer page says how to build it.
- After a change in `packages/cad`, commit and run `scripts/check-assets.sh`, since a helper change can move every part that uses it. It rebuilds every model and fails when any file under `parts/` changes.
