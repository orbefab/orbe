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

Every other file in the folder is published, such as a ROM with its licence files. `model.py`, `asset.json` and build output are not.

The fields of `part.jsonc` hold these.

- `format` is the oldest part format that reads every key in the file. A key that needs a newer one makes the reader say `set "format": N in this part file`.
- `part`, `version`, `title`, `summary`, `tags` and `license` make the catalog row. `real` names the maker, part number and datasheet, or `"generic": true` with a representative part.
- `docs` maps each sheet's name, with its revision, to a URL or `null`. `buy` gives a seller, a URL and the date the link was checked.
- `pins` maps each pin name to its lead numbers. The 3D model's anchors use the same numbers.
- `model` is the engine `kind` and its values. Every `{ "value", "unit" }` carries a `source`, which is `"user"`, `{ "closed_form": { "note" } }` or `{ "datasheet": { "doc", "at", "basis" } }`.
- `ratings` sits inside `model`. `readings`, `view`, `joints` and `params` say what a session reads and draws.
- `parts`, `wires`, `layout` and `uses` build a part from others, such as a board. `uses` names each child's version.
- `not_simulated` lists `{ "what", "why" }`, and `pins` when the gap is on certain pins.

Copy the shape of a close part, such as `led-5mm` for a simple one, `dht22` for a sensor with two models, `relay-module-1ch` for a module, `nano-board` for a board.

## The check loop

Build the binary once with `scripts/queue.sh cargo build -p orbe`. `orbe` below is `target/debug/orbe`.

```sh
scripts/model.sh <id>                                             # after any change to model.py
scripts/queue.sh cargo nextest run -p orbe-scene -p orbe-registry # the reader, the cards, the models, the repo registry
orbe test blocks/<block>                                          # each Block that places the part, from the repo root
orbe registry build . <out>
ORBE_REGISTRY=file://$PWD/<out>/{name}.json orbe part <id>        # the card; the path must be absolute
scripts/registry.sh target/debug/orbe <out2>                      # a published part changed without a new version
```

Find the Blocks with `grep -l '"<id>"' parts/*/part.jsonc blocks/*/scene.jsonc`, then the same for each board it finds.

A clean run does not prove these things.

- No check compares a value with its sheet. Open each cited page and compare each number.
- A Block test checks a few points. A fit can pass at 10 and 40 °C and still be far off at the ends of the sheet's range. Compare the curve with the sheet's table across the whole range.
- The asset step checks seating, leads and node names. A body with pin 1 at the wrong corner, or the wrong size, passes.
- `scripts/registry.sh` compares with release tags only. A version raised since the last tag takes further edits without another raise.

## Values and ratings

- Each value cites the document, its revision, and the table, figure or page in `at`. A fit names the points it went through. A closed form shows its arithmetic in `note`. A value cited without that is impossible to check.
- A rating is the sheet's absolute maximum, because a warning tells the agent the real part could be damaged. When the sheet has none, the largest load it characterizes may stand in, with `"characterized": true`, and the warning then says so instead of calling it a rating. When the sheet gives neither, the rating is `null`, which means unrated. Never invent a round number, because the warning prints it as the sheet's limit.
- Read the conditions on a limit. A supply minimum often holds only at a lower clock, and a power maximum only up to some temperature. Use the limit at the part's own clock and range, or say what is left out in `not_simulated`, since the warning fires against the one number you write.
- A sustained rating's `tau` comes from this part's own sheet, such as its thermal time constant or a test pulse, and never from another part, because the filter stands for how fast this body heats. A rating with no `basis` takes its kind's, and for power that is a 10.2 ms mean made for a load a PWM pin switches. It fits a battery or a thermal sensor no better than a borrowed figure does.
- Parts that share an engine model, such as two packages of one chip, each hold a copy of its values. Change them together, because a test fails when the copies differ.

## A simpler part inside a board

Outside is anything firmware, a test or the user can read. That is pins, serial, screens, LEDs, ADC codes, the voltage and current at every header pin, connector and terminal, every reading a part's card lists, and every warning with its kind, part and time. Inside is a board's or module's own parts and nets, which only probing the board itself reaches. Agents act on outside readings, so a stand-in that keeps them changes nothing they rely on.

Inside a board or module, a part may give way to a simpler stand-in, such as a resistor, a fixed drop or a plain trace, or be left out, only when all four hold.

- Every outside reading still matches the full model within the board's ratings, in the Block and in each hard case inside them. The ratings are the supplies, currents and voltages specified for the board and its inputs. Digital readings and each warning's kind, part and time match exactly, and analog readings fall within 0.1%. The hard cases are power from every input the board has, brownout, overload, back-feed and a power cycle. Beyond the ratings a reading may differ when the card names the difference, since nothing specifies the real board there.
- Any outside job the part does, such as switching, protecting, limiting or timing, is kept, or the card names the case where it is not.
- Its warnings on an outside fault still fire, or the card says they do not.
- A `not_simulated` note says in one sentence what stands in for what and which inside reading changes.

Never do it for a part the user places, where an engine shortcut with guards is the only path. Never do it for a part whose job the Block or the user tests, or with a stand-in that changes an outside reading without saying so. An always-on supply switch inside a board may become a plain trace when the four hold. A switch the firmware turns off may not, since switching is its outside job.

Rail capacitors take the same test. One that changes an outside reading, such as hold-up when power is cut or a weak or back-fed rail, stays in.

The PR carries the proof. It compares the outside readings with the full model's in the Block and the hard cases, explains every line `scripts/run-hashes.sh` changes, and measures the speed with `scripts/check-speed.sh`, as the [engine-model skill](../engine-model/SKILL.md#speed) runs them.

## Text

- `summary` is the search line and the first thing `orbe part` prints. It says what the part is and the behaviour an agent needs that the pins do not show, timing quirks included, such as a sensor that returns the reading it took at the read before. A listed part's summary holds at most 30 words and 200 characters, and a test checks it.
- Each `not_simulated` note is one short sentence, at most 160 characters, about what the real part does that the simulation leaves out or stands in for, because `orbe part` prints each one whole. Where a value came from belongs in its `source`, not here.
- JSONC comments are published with the file, so keep them to what a reader of the part needs.

## Versions, formats and listing

- Once a release tag has published a version, any change to the folder takes a new version, because the site keeps serving the published bytes at that version. So does every part whose `uses` names it, and every Block whose scene places it or a board that holds it. `orbe registry build` fails when a `uses` names a version the tree lacks. `scripts/registry.sh` prints `` `<id>` <version> has other files than v<tag> published at that version `` (or `other dependencies` for a parent or a Block), names the file to raise, and exits 1.
- Raise `format` only for a key an older orbe cannot read. A part's format sets the oldest orbe that installs that version, so a needless raise keeps users of an older orbe on the version before.
- A part people pick goes in `PART_SECTION_BY_ID` in `apps/site/src/sections.ts`. `pnpm --filter @orbe/site test` fails on a listed part with no section. A part that only sits inside a board, such as an SMD chip or a 0603 resistor, goes in `unlisted` in `registry.jsonc` instead, so search does not offer a part nobody places alone. Hiding or showing a part needs no new version.
- Leave `apps/site/pictures` alone. Its keys follow the catalog the release tags publish, and the [release skill](../release/SKILL.md) draws the pictures after the tag.

## The 3D model

- Build only with `scripts/model.sh <id>`, since running `model.py` alone writes nothing the checks accept. Rebuild only the parts you changed, so other parts keep their bytes. It runs `model.py` in `packages/cad/.venv`, checks the result, and writes the GLB, the anchors and `asset.json` only when every check passes. CI never builds a model, so commit what it writes. It never installs. When it stops, it prints the command it needs, such as `uv sync --project packages/cad --frozen` or `pnpm install --frozen-lockfile`. [A part's 3D model](../../../docs/registry.md#a-parts-3d-model) lists the checks.
- Reuse `packages/cad` before drawing by hand, so shared outlines stay the same in every part. `tht`, `ic`, `chip` and `header` hold the common bodies and leads, `color` the finishes, `mark` printed text, and `glb.write` the export. A colour is a `color` surface such as `plastic("#EEEDE6")`, given with `paint`. A bare tuple is refused.
- Draw in the part frame, in mm with +Z up and the seating plane at z = 0. Only the leads go below z = 0, because a body below it would sink into the board, and the seating check fails it.
- Write one `glb.Anchor` per lead in `pins`, numbered from 1, at the lead's tip, with `kind` `leg`, `socket` or `pad`. The viewer seats and wires the part by these tips. Name each node that `view` and `joints` name, since the merge drops every other name.
- Take sizes from the sheet's drawing and mark a guessed size `# verify`. Put lead 1 where the drawing puts it, and say in the docstring which lead sits on which side. The checks cannot see a mirrored part.
- Look at the result before you commit, since no check sees the shape. In a scratch folder, copy the part to `parts/<id>/`, write a `scene.jsonc` that places it and names a ground, then `orbe open` and `orbe show`. Compare it with the drawing from the top and the side. An `orbe` built without the viewer page says how to build it.
- After a change in `packages/cad`, commit and run `scripts/check-assets.sh`, since a helper change can move every part that uses it. It rebuilds every model and fails when any file under `parts/` changes.
