# Decisions

Investigations may challenge any of these, with reasons.

## Firmware toolchains are not ours (Oct 31 2026)
The engine runs firmware built with any toolchain, and users bring whatever they like. Orbefab never builds its own compiler. The skills recommend existing tools: arduino-cli for AVR/Arduino, ESP-IDF for ESP32.

## Entry points (Nov 1 2026)
- The CLI is `orbe`. If it ships through npm, where `orbe` is taken, a scoped package can still install an `orbe` binary.
- A background process per session holds the simulation, so short commands share state. Headless is the normal case for agents and CI. Headed opens the viewer on the same session, and the person can interact too.
- The simulation pauses between commands by default, and plays, pauses or steps when told. Sessions end after 2 hours.
- Files are the record: the scene, part files, tests and the paths of firmware the user built. The live session is the agent's working loop.
- Scenes are data files. No Python scenes at first.
- Tests are command files, `tests/*.test`, with `expect` lines.
- Output is plain text, or JSON with `--json`.
- A recording is for replay and checking only. To continue, rerun the commands on the scene.
- The ESP32-S3 gets its time from a scheduled `console` file the scene names. There is no live send command.
- Skills work with every agent: a thin stub, installed with skills.sh, points at the CLI, which serves the full skill for its own version.
- No MCP server for now. One comes only if a use appears.
- No legacy. Nothing is kept for compatibility with old scenes.

## No hidden actions (Nov 4 2026)
A command does what it names and nothing in the background. Where `orbe` could guess or quietly fix something, it stops with a clear error that says what happened and what to run instead. A reply carries what concerns its own command (its result, its errors and how to fix them), and nothing unrelated is added to every reply.

## A flag before the command runs it (Nov 22 2026)
`orbe --json open` runs `open`, the same as `orbe open --json`. A flag may come before the command name. A repeated flag that the command takes once counts once. `--help` and `--version`, and their short forms, still come first.

## Parts (Nov 4 2026)
- A part is one real physical object, defined in one file, `part.jsonc`. Every field is optional except `format`. A part may have an engine model, children (`parts`, `wires`, `layout`), both or neither.
- [Part formats](registry.md#part-formats) says what a part `format` covers and what each number adds.
- A part with no model that only joins the wires that reach its pins, such as a pin header, says so with `"joins_only": true`. `orbe lint` then asks it for no model.
- `registry.jsonc`'s `unlisted` names the parts `orbe search` and the site's parts list leave out. A part file's `listed` field is ignored, so hiding a part does not change its record, and the part format stays 1.
- A scene is not a part. We ship parts only.
- A param is a number, a choice or a file. A choice picks a named set of values and may tint the 3D model. A param never changes pins or shape. A 5 mm or 3 mm colour is its own part, because a choice cannot set the brightness readings: each colour has its own forward fit, ratings and light thresholds. `led-5mm` and `led-3mm` are the red ones and have no color param. The outline is one script per size, and each colour's model paints its own tint. A 0603 or 0805 still shares one fit and takes a required `color` choice.
- A part with children passes a param to a child with `{ "param": "<name>" }` on the child, as a prop passes through a component. The whole value passes, with no arithmetic for now.
- Catalog parts name the real object in `real` (maker, part number, datasheet), and every model value cites its source.
- A part's files, such as the ESP32-S3 ROM, live in its folder. A file param's `default` names one, as a path relative to the part file.
- A project reads only inside the scene's folder, the project root: the scene, each part file by id or by path, such as `"type": "./my-part"`, each part's GLB and anchors, and each file param. An absolute path, a `..` that steps out of that folder and a link that leads out of it, such as a `parts/` or a scene that is a link elsewhere, are refused, with a hint to copy the file in. A link that stays inside the folder is followed. A Block reads its parts from the `parts/` beside `blocks/`, and each of those part files reads only inside that `parts/`, and a file param it writes only inside the part file's own folder. The read opens that folder and then each name in the path from the folder before it, never letting the system follow a link, so a folder another program swaps for a link out while the file is read cannot lead the read out. Opening a name that way needs a Unix system, so elsewhere a scene does not read these files from disk. This protects everything beneath the project folder. The folder you open, the folders above it and orbe's installed catalog are trusted as named, so a program that can swap those already controls what orbe reads. `orbe test` lists and reads `tests/` the same way, inside the project's folder, and a test's `open` names a scene in that folder by its file name. A test path named on the command line is looked at only inside its project, the nearest folder above it that holds `scene.jsonc` or `parts/`, each found inside that folder, and a folder that is a project only through a link out of a project above it is not one, so a link in one project never runs another's tests. A hard link is a second name for the same file, not a link to follow, and nothing on the disk tells which folders hold its other names, so a file hard-linked into the project from outside reads as the project's own. Every file orbe reads from a project or a registry on disk is read only when it is a file, never a pipe or a device, opened so the open does not wait, and only up to 256 MiB, and one command reads at most 256 MiB across all its files. Each live command a session or a test runs counts as one command of its own, and the test files one `orbe test` reads count together toward its one budget.
- A file param reads its file `"as": "text"`, into the model as a string, or `"as": "blob"`, as bytes. A blob param writes `{ "sha256", "bytes" }` at its `sets` pointer, and the reader hands the bytes to the engine beside the netlist. `"as": "blob"` needs part format 2, so only a part that uses a blob declares it. A scene's format is its own, and scene format 2 adds `network`.
- A part states its readings. A red 5 mm LED is `lit` above 2 mA, `dim` above 100 uA and off at or below 100 uA. `brightness` is the average forward current over the last 20 ms, the time since t = 0 when the session is younger. 2 mA is the lowest current of the forward fit. 100 uA is ten times that LED's 10 uA reverse-current maximum, and its datasheet rates luminous intensity at 10 mA, so the glow is full there. Blue and white are full at 20 mA. The 5 mm blue and white and the 3 mm blue are off at or below 500 uA. The 3 mm white is off at or below 100 uA. `orbe part` prints the thresholds.
- A 7-segment display's `digit` reading, `"of": "segments"`, is the digit 0 to 9 when the segments a to g a viewer sees glow are that pattern, `blank` when none of them glows, and otherwise the glowing letters. 6 without its top bar, 9 without its bottom bar and 7 with f are 6, 9 and 7. The decimal point is its own segment and does not change the digit. `get @disp` and `get @disp.digit` print it, and `expect @disp.digit 8` checks it. A segment glows above the reading's `above`, 0.2 mA on the TOPLITE parts, so a dim segment counts, while its own `lit`, `dim` and `off` stay the LED's rules. The reading starts at the last pattern the drive had not shown in the last 20 ms. A static change reads at the next 1 ms sample, and a segment that went dark before it never mixes in. PWM and multiplexing at 100 Hz or faster repeat their patterns within 20 ms, so the digit holds through each dark part of the cycle. The page glows each segment by that segment's current.
- A buzzer's pitch is a reading, `"of": "hz"`: the note a listener hears, from the full cycles, rise to rise, of the pins that can drive the part through resistors and transistors. The rule it meets: at every sample, `hz` is 0, the note that was playing, or the note now playing, within 0.5% of the timer frequency, and never any other pitch. It shows the note now playing no later than the end of that note's first full cycle after its start. A `tone()` start pulse is not a cycle. A drive whose high and low differ, such as narrow PWM, shows from the end of its second full cycle, since its first looks the same as a start pulse and the half-cycle after it. It reads 0 within 17 ms after the drive stops or the coil loses its swing, and a steady PWM at any duty that sounds reads the PWM rate. A cycle counts when its high and low agree within 0.5% of the cycle, as `tone()`'s do, or repeat the cycle before, as PWM's do. The reading is the median of the cycles that count and are within 0.6% of the latest, on the pin whose counting cycle ended last, so an interrupt that delays one edge does not move it. A cycle that spans a note change counts only when it is within 0.5% of the old note or the new one, so no blend reads. A pin rests after 17 ms with no edge, longer than the longest half-cycle `tone()` makes on a 16 MHz Uno or Nano, and when the pin with the latest cycle rests the reading is 0. The coil must swing 0.2 V since that cycle began and within the last 17 ms, from samples every 20 us and the average between them, so a part whose supply is cut reads 0 within 17 ms while its pin still plays, even at 31 Hz, whose cycle is longer than that. A pitch above 20 kHz reads 0. The resistor's `rating.voltage` counts the time from the first pulse outside the window to the last loud sample of the last, with gaps under the same 17 ms, and nothing while the part rests. Earlier rules, a median per note, two agreeing cycles to start a note and a filter for pulses 4 times shorter than the half-cycles after them, each broke a case a random melody finds.
- An addressable LED's colour is a reading, `"of": "rgb"`: the red, green and blue each of its LEDs last latched, and when the part last latched. It is a value, not a light state, so `get` prints it as `rgb(255,0,0)` and `expect` checks it as `@led1 rgb(255,0,0)`. A word that starts with `#` is a comment on a command line, so a colour is not written in hex. A `view.glow` by that reading glows in the latched colour. A chain's `DOUT` and that reading need part format 3, so an older orbe says it needs a newer one, and a part before format 3 keeps its `DOUT` off the chain.
- A key an older orbe refuses raises the part format, so that orbe says the part needs a newer orbe. It does not report a syntax or netlist error inside a catalog part. What each format adds is in [Part formats](registry.md#part-formats).
- `joints` say what moves, such as a button's plunger, and `controls.press` names the joint it drives. Joints between two parts come later.
- A number param with `"live": true` changes while a session runs, as a person turns a potentiometer's knob. The part file says so, not the session, so a later part opts in the same way. A live param has both bounds, or none and a `step`, as an encoder's detent count, sets the one field the engine moves in place on its kind, such as a potentiometer's `/position`, and sits on a part whose model is one engine part. A joint that turns `by` that param follows it, half its `range` each way from where the model draws it at the middle of the param's range.
- Versions are three numbers. A patch or minor version can't change a passing test.
- A release is a patch when nothing under `packages/` and `Cargo.lock` changed since the last tag, and a minor otherwise. `scripts/next-version.sh` prints the next version by that rule. The release takes it, and the registry names it on a part whose format no tag reads, so the catalog never asks for a patch that will not ship.
- Parts that share an engine model, such as two packages of one chip, each hold a copy of its values. A check keeps the copies equal.

## Catalog and projects (Nov 4 2026)
- The catalog is a registry: a static index plus one archive per part version, shaped like shadcn's registry. `orbe` reads it itself.
- `orbe add <id>…` downloads the latest parts, and the parts they use, into the project's `parts/<id>/`. A part a board is built from is nested at `parts/<board>/parts/<dep>/`. `orbe add` installs the highest version. `id@version` is a usage error, and the hint is the bare id. A folder already at `parts/<id>/` for an id the command names is `part_exists`: the command writes nothing, and the hint says to remove it and run the same `orbe add`.
- `orbe add`, `orbe search`, `orbe part` and `orbe blocks` fetch. `orbe check`, `orbe open`, `orbe test` and `orbe show` never do. A missing folder is `part_missing`, and the hint is the `orbe add` command that downloads it.
- The copy is the project's. Editing it is the user's, and `orbe check`, `orbe open` and `orbe test` read `parts/<id>/` as it is. They do not compare it to the registry. The hash of a part's published files is the folder hash a registry record stores. Build output in the folder is not one of those files, and neither are `model.py` and `asset.json`. Those build the 3D model. The GLB is published. A fresh clone holds every part it downloaded and can check them offline.
- Parts from other registries are named `@<registry>/<id>`. The first release reads the official registry only.
- 3D models live in plain git, in the part's folder.

## Blocks (Nov 8 2026)
- A Block is a small circuit that works: a board, parts, firmware and tests. `blocks/<id>/` holds `block.jsonc`, `scene.jsonc`, `firmware/`, `build/<name>.ino.hex`, `tests/` and `README.md`. It replaces `examples/`.
- `block.jsonc` holds what a Block's catalog card needs from the Block itself: `block` (its id, the folder's name), `version`, `title`, `summary`, `board`, `tags` and `license`. It does not list parts, since the scene names them.
- A Block commits no part copies. A folder that holds `block.jsonc` is a Block, and the reader resolves each id its scene names from the `parts/` beside `blocks/`, when the folder above `blocks/` holds `registry.jsonc`, as a registry's source does. A Block anywhere else, such as one downloaded on its own, reads no `parts/`, so it never reads above its own folder, and each id it names is missing with a hint to remove `block.jsonc`. A Block in this repo then always runs the parts of the commit it sits in, so a part change that breaks a Block fails that commit's checks.
- A Block is self-contained. Its sketch and the licences that image carries sit in `firmware/`. The scene names the image as `build/<name>.ino.hex`, the file `arduino-cli compile --output-dir build` writes, so a build overwrites the shipped image. The path works in the Block and after it is installed.
- If a project ignores `build/` in git, a fresh clone fails `orbe test` with `firmware_missing` until it builds, which is the honest result.
- `orbe add <block>` installs a Block into a project. It copies the parts the scene names into `parts/`, as `orbe add <part>` does, then writes `scene.jsonc`, `firmware/`, `build/<name>.ino.hex`, `tests/` and `README.md`. A part folder already there is `part_exists` and the command writes nothing. `block.jsonc` stays behind, so the installed project is not itself a Block.
- `orbe add` never merges a Block into a scene. A project that already holds a different `scene.jsonc`, or any other file the Block brings, is refused before anything is written, and the hint installs into an empty folder. A file already there with the Block's bytes is kept when the part folders are not there yet. When those folders are already there, the command is `part_exists` and names the folders to remove, then the same `orbe add`.
- Parts and Blocks share `orbe add`, so a Block id is never a catalog part id. A test fails when one is both, and one word names one of them.
- A Block has a version, like a part. `orbe add <block>` installs the latest version. Naming a version is refused, and the hint is the bare id.
- A Block's registry record lists every part its scene runs, at the versions in the same build. The build does not run the Block's tests. In this repo `scripts/check.sh` runs them against the parts of the same commit.

## Registry (Nov 8 2026)
- `orbe registry build <src> <out>` builds a registry from any folder of `registry.jsonc`, `parts/` and `blocks/`, so another registry is built with the same `orbe` its users run. The code is the `orbe-registry` library, and the cards come from `orbe-scene`, the same as `orbe part` prints.
- `registry.jsonc` names the registry, such as `@orbefab`, and its homepage, and the index carries both, so an index says which registry it is wherever it is mirrored or merged.
- Item types are `part` and `block`, with shadcn's field names.
- Every record sits at `<id>@<version>` and never changes once served, and its files sit at `files/<sha256>`. Hash dedupe is the only optimisation. A record has no `usedBy`, since that grows with the registry.
- Publishing keeps each tag's records. See [Registry versions (Nov 22 2026)](#registry-versions-nov-22-2026).
- The index and every record carry `"format": 1`. Clients ignore fields they do not know, and removing or changing a field raises the format, so the schemas allow fields they do not name.
- A field with no value is left out, never `null`.
- A dependency is `[@<registry>/]<id>@<version>`, though the build writes only bare ones today, so a parser written now reads cross-registry dependencies later.
- The URL template has one `{name}`, in its last path segment. A client fills it only with `index` and takes every other URL from the index and the records.
- Records stay camel case, as shadcn's are, and `orbe part --json` stays snake case. [registry.md](registry.md) gives the exact mapping and a test converts every catalog part both ways.
- A project holds one folder per part id it adds, `parts/<id>/`, and nests the parts that part is built from inside it. `orbe add` downloads the latest version from `@orbefab` at `https://orbefab.com/orbe/r/{name}.json`. [registry.md](registry.md) is the client contract.

## Registry versions (Nov 22 2026)
- [Versions](registry.md#versions) says which tag's bytes stay served, how a row's `orbe` is chosen, and that a published version does not change. The publish step works out what a part needs, so nobody raises a parent's format by hand.

## Scenes (Nov 4 2026)
- A scene is its own kind of file, usually `scene.jsonc`. Its keys are `format`, `$schema`, `parts`, `wires`, `layout`, `ground`, `nets`, `sim`, `world` and `network`. Scene format 2 is format 1 plus `network`, so a scene without it stays format 1. Scene format 3 adds nothing a scene can use, since orbe 0.6.0 reads it and refuses `mate`. Scene format 4 is format 3 plus `mate` in `layout`, so orbe 0.6.0 refuses a scene that mates by its format and asks for a newer orbe. It has no `pins` or `params`, and no file can use a scene as a part.
- Scenes and part files are JSONC: JSON plus `//` comments and trailing commas, nothing more. A file may carry a `$schema` key, which `orbe` ignores. No schema file is generated.
- An instance has a `type` (a catalog id, or a `./` path to a part of your own), its params, and an optional `not_simulated` reason.
- `wires` lists pin pairs, such as `["nano.D2", "btn1.a"]`, and `orbe` works out the nets. Every wire has a kind. `jumper` is the default and is drawn. `trace` (copper on a board) and `contact` (two pins touching, such as a leg in a breadboard hole) are not drawn. Drawing traces comes later.
- `layout` sits in the parent, keyed by name, with `{ "at": [x, y, z], "rotate": [rx, ry, rz] }` in mm and degrees. The rotation is about the parent's fixed X, then Y, then Z, URDF's order. In a scene, `on` plugs a part into a board's holes in place of `at`, as [Breadboards](#breadboards-nov-8-2026) says, and `mate` puts a part's connector into another's, as [Connectors](#connectors-dec-3-2026) says.
- A net takes the name of its smallest label. A hole never names a net. The ground net is named `GND` when the scene's `nets` does not give that name to another net. Otherwise it keeps the name it already has, such as `nano__GND` when `nets` uses `GND` for another net, or the name the scene gave this net. A scene can name nets in `nets`, such as `"GND": "nano.GND"`.
- Nested names flatten for the engine by joining with `__`, so `@nano.D13` is the net `nano__D13`. Names may not contain `__`.
- A viewer edit goes to the file that holds what it changes. If that file is used more than once, the viewer asks first. A part with no position is placed by the viewer for drawing only, and nothing is written until a person drags it.
- Two hashes: one over every project file read, which guards writes, and one over the netlist, which says whether the simulation is current.
- The ESP32-S3 takes one file param per flash image, `partitions` and `app`. Its ROM is a file in the chip part's folder, named by a file param's `default`.

## Checking (Nov 4 2026)
Type checking, linting and runtime diagnostics are separate.
- `orbe check` type-checks: do the files describe a valid circuit? Every finding is an error. `orbe open` runs it first.
- `orbe lint` runs `orbe check`, then lint rules that never block, such as a part with no position or an unconnected pin. It includes the engine's static checks, such as a floating net.
- A part lists the pins its design leaves open in `open`, such as `"open": ["AREF"]` on the Nano and the Uno. `net.floating` is left out for the net of one of those pins while no scene wire reaches it and every other pin on the net, other than a hole, belongs to that part or a part inside it. A hole that only seats that pin, with nothing else in its strip, does not reach the net. A scene wire, another part's pin, or a wire to a hole on the net still warns. `open` does not change the model, so the part format stays 1. A binary that does not know the key refuses the part file.
- A part that holds both a source and a chip, such as a board, runs with nothing wired to it, so lint does not call it unconnected. The rule reads the engine model kinds, not part names.
- Runtime diagnostics come only from `run`, `step` and `test`.
- `orbe open` shows type errors and the engine's static warnings.

## The nano board (Nov 4 2026)
- It is built from 14 leaf parts, 28 children in all, wired with traces. The viewer draws it by composing its children's 3D models, with no merged model.
- Its header children sit at z = 0 with their plastic under the board, so it seats on a breadboard.
- A6 and A7 read their voltage. They are the 328P's `ADC6` and `ADC7`, which the engine's `atmega328p` kind has as pins of the TQFP.
- Its 16 MHz clock is a three-terminal ceramic resonator, until a clone's photo says otherwise.

## The uno board (Nov 8 2026)
- It is drawn as the common CH340G clone, with the ATmega328P in a DIP-28 socket. Its files transcribe connectivity, values by role and measured positions, and they copy no drawing, text or logo. The only licensed source is the CC0 photo of the clone. Arduino's board and schematic files are not used, so every file of the part is MIT OR Apache-2.0.
- Its bare board is its own `model.py`: the outline, the holes, and a printed pin legend with no names or logos. It holds 21 leaf parts, 50 children in all.
- It runs from USB through F1 and Q1, as the Nano does. 3V3 comes from its LP2985, on the engine's fit. VIN, the barrel jack and the 5 V regulator are not simulated, and a wire to VIN is an error that says so.
- Q1 is `pmos-fdn340p-sot23` on the engine's `pmos` kind. R15 and R1 (10k placeholders) bias its gate; because VIN, D1 and the 5 V regulator stay out, R15's far end sits on ground rather than VIN, so the divider holds the gate near 2.5 V and USB keeps Q1 on.
- D13 drives the L LED through 1k, as on RobotDyn's board. D13 with its pull-up on then reads low, about 1.45 V. A clone that buffers D13 through an LM358 reads high there.
- The 16 MHz clock is an HC-49 crystal, as the clone's photo shows. The crystal is not simulated. Its load capacitors are, held at 0 V as the resonator part holds its own, so each clock pin has a DC path.
- The capacitor on AREF starts where the circuit's DC solution puts it, with no held voltage. A 0 V hold would pull a rail wired to AREF to 0 V at t = 0. AREF with nothing wired to it has no DC path. The part lists `AREF` in `open`, and a hole that only seats the pin does not reach it, as [Checking](#checking-nov-4-2026) says.

## Breadboards (Nov 8 2026)
- Two parts: `breadboard-830`, BusBoard's BB830, with 63 columns and four 50-hole rails, and `breadboard-400`, a generic half-size board with 30 columns and four 25-hole rails. Each `model.py` builds its board from `packages/cad/cad/breadboard.py`.
- Every hole is a pin with one lead. A terminal hole is named by its row and column, `a1` to `j63`, as the board prints them. Rows a to e and f to j sit on either side of the 7.62 mm centre channel. The rails follow the BB830 datasheet's drawing (Rev 7, page 2). Beside row a, the outer rail `W` is + and the inner rail `X` is -. Beside row j, the inner rail `Y` is + and the outer rail `Z` is -. A rail's red or blue line runs on the side away from its partner rail. A rail hole takes the number of the column it sits beside, so `X20` is beside `a20`. Rail holes come in groups of five with a gap every sixth column, so some numbers have no rail hole, such as `W6`.
- The model lies with row a at -Y and column 1 at -X. That is the datasheet's drawing turned half a turn, not mirrored: the drawing has row A at the top and column 1 at the right. So the board's printed numbers run the way the drawing's do, read from the row j side.
- The datasheet gives no distance from a rail to the rows. The model puts the inner rail 3 pitches from row a or j and the outer rail 4, and both stay marked `# verify`. The Blocks rely on the inner rail's 7.62 mm: their 10.16 mm pull-down resistor, from row b, lands in `X`.
- `orbe part` and the hint for an unknown hole name only holes that exist. The holes read as rows that share their columns, as `rows W to Z at columns 1 to 5, 7 to 11`, and a strip reads as its runs of holes, so a rail lists its groups of five.
- Which holes are joined is data, in the part's `holes` field: `{ "depth": 8, "strips": [["a1", "b1", "c1", "d1", "e1"], …] }`. A strip is the five holes of a column on one side of the channel, or a whole rail. The reader joins a strip's holes as it joins a part's own traces. Two other ways were weighed. A child part per strip, each with its own model, would cost a node and a draw call per strip. Part `wires` of kind `trace` would take 700 pairs on the 830, which the viewer must skip. A clip in a breadboard is not copper on a board either, and the viewer, hover and lint need each strip whole, which a list of pairs leaves them to rebuild.
- The 830's rails run its whole length. Its datasheet gives four 50-hole power rails and draws each as one. A part for a board with split rails lists each half as its own strip.
- A hole's anchor is a socket cut into the body, so it has `"node": null` and the merge keeps no node for it. A breadboard is four meshes, one per material, so it costs 4 draw calls however many holes it has. The asset step checks that each such socket has a vertex of the model within 1 mm of its mouth.
- A hole names no net, and a net that reaches no engine pin is never written. So empty holes add no unknowns to solve and no lint warnings, and a net through a strip takes the name it would take wired pin to pin. Each Block's netlist is the same bytes on a breadboard as wired directly, and a test keeps it so. The same netlist gives the same run folder.
- A part plugs in through `layout`, with `"r1": { "on": { "a": "bb.d25" } }`. The named pin's leg goes into the named hole. `rotate` turns the part about Z on the board, and the part turns with the board. Every other leg must land in a hole too. A lead whose tip stays on or above the seating plane does not enter the board, so it is not a leg. The part then shifts by the mean of its legs' offsets, and each leg must sit within 1 mm of its hole's centre, as a lead flexes, so a 6 mm switch's 6.5 by 4.5 mm legs fit 7.62 by 5.08 mm of holes. The part's seating plane sits on the board's top. A leg longer than the hole is deep raises the part, as an LED stands on its legs. Each leg's pin then joins its hole as a `contact` wire does.
- `on` needs a board with `holes` and an `at`, and the board turns about Z only. A part takes `on` or `at`, not both, and nothing plugs into a part that is itself plugged in.
- A pin on two or more legs of one part goes in by its lowest lead: a switch's `a` by lead 1, an `atmega328p-dip28`'s `GND` by lead 8. A scene names pins, not leads, so `on` has no other way to choose. Naming the hole another of the pin's legs would land in seats the part elsewhere, a different circuit that checks, so the skill shows that case. A label on two leaf pins, such as the Nano's `GND`, names no one hole, so `on` refuses it.
- `orbe check` fails a leg in the centre channel or off the board, a leg more than 1 mm from its hole, two legs in one hole, a wire end in a hole a leg or another wire end already names, and a hole or pin the part lacks. A leg error names the leg and the hole. A shared hole names the hole and both leads. Its hint lists every free hole in that strip, in strip order, as `a hole holds one lead. free holes in this strip: bb.c1, bb.e1`, or says `a hole holds one lead, and this strip has no free hole`. Two hints in one check may list the same hole. Two pins of one part in one strip stays the `scene.shorted` warning.
- A missed leg's hint is a placement that was tried. It is the first quarter turn of 0, 90, 180 and -90 from the same hole that seats every leg in a free hole with no strip joining two of the part's pins. Else it is the nearest hole within 10.16 mm, with a quarter turn, that does. Else the hint says no quarter turn seats the part there. Quarter turns are on the board's grid, so a resistor at 45 degrees is offered 0, not 135.
- Jumpers stay `wires`, as `["bb.c1", "bb.c25"]`, and are drawn from hole to hole. A jumper may still end on a pin off the board, such as the Uno's headers.
- `orbe lint` warns `scene.shorted` when two pins of one part sit in one strip, such as a resistor along a column, and its hint is found the same way.
- Hover on a hole gives its ref and its strip, as `@bb.b20` and `strip bb.a20 to bb.e20`.
- `on` was weighed against two other forms. With `at` and a `contact` wire per leg, the agent works out millimetres from the hole grid and lists every leg, the scene repeats the board's geometry, and a leg one hole off gives a different circuit with no error. `mate` joins two connectors by the frames their part files declare, which is more than a hole needs. `on` takes one hole, and every other leg follows from the part's own anchors, so an agent writes a hole name and gets an error that names the leg that missed.

## Connectors (Dec 3 2026)
- A connector part declares its connector in `mate`, as `"mate": { "kind": "usb-mini-b", "as": "socket", "at": [x, y, z], "rotate": [rx, ry, rz] }`. `kind` names the connector as an id, such as `usb-mini-b`, and `as` is `plug` or `socket`. `at` and `rotate` give the mate frame in the part's frame, in mm and degrees, and each is zero when left out. The frame's origin sits on the mating face and its +Z points out of it, the way the other half comes in. A socket may name the part that usually plugs into it with `"plug": "<part id>"`, which only hints use. `mate` needs part format 10, since orbe 0.6.0 reads part format 9 and refuses `mate`.
- A scene mates a part with `"usb": { "mate": "nano.usb" }`. The target is a scene part or a part inside one, such as a board's socket. orbe places the mated part so its mate frame sits on the target's, facing it: the origins meet, the two Z axes point at each other, and the Y axes agree. The target's scene part may sit at its `at` or on a breadboard with `on`, and the mated part follows it. Each pin of the mated part then joins the target's pin of the same name, as a `contact` wire does. `mate` needs scene format 4.
- `orbe check` refuses a mate whose kinds differ, two plugs or two sockets, a second plug in one socket, a part with `at`, `rotate` or `on` beside `mate`, a part or a target with no `mate`, a target whose scene part has no position or is itself mated, and a pair that shares no pin name. Only a scene mates. A part's own children are placed with `at` and `rotate`.
- A board copy whose socket predates `mate` holds its own supply. A cable mated into it would add a second one, so the refusal names the copy's version and how to replace it, as ``` `nano.usb` is usb-mini-b 0.2.2 with no `mate`; it supplies its own 5 V ``` with the hint ``` remove `usb`, or update the board: rm -r parts/nano-board && orbe add nano-board ```.
- A mated part has a position for lint, and its body inside the target's scene part is no overlap.
- A board's USB socket holds no supply. USB power is a cable part mated into it: `usb-cable-mini-b` for the Nano, `usb-cable-micro-b` for the ESP32-S3-DevKitC-1 and `usb-cable-b` for the Uno. Each holds the host port as the unlisted `usb-host-5v`, an ideal 5 V source rated 0.5 A (USB 2.0 Table 7-7, `ICCHPF`), wired to its plug's `VBUS` and `GND`, so a run names its current `#usb__host.i`. The cable leaves out its wires' drop, USB data, enumeration's 100 mA before configuration, and the host's over-current shutdown, and its card says so.
- A board with no cable has no supply unless the scene wires one, so `orbe check` warns `scene.no_supply` and the hint offers the cable. A board run from a battery alone, as `nano-9v-regulator` does through VIN, has no cable.
- A cable's model is its plug, boot and about 40 mm of cable falling to the table. One GLB holds one height, so each cable is drawn for its board as the Blocks place it: the Nano and the DevKitC-1 on a breadboard, with the mouth 14.84 mm and 11.65 mm up, and the Uno lying on the table, 7.05 mm up.
- Both of the DevKitC-1's micro-B sockets join `VCC_5V`, J2 through D1 and J4 through D7 on the sheet. Neither diode is in the catalog, so both are straight wires, and a cable in either socket powers the board. Two ideal sources then meet on one rail, so cables in both stop the run with `solver.singular`, and the card says so.

## Supply (Dec 3 2026)
- A chip that runs firmware, the ATmega328P or the ESP32-S3, whose supply pins reach no source is `warning[scene.no_supply]`, from `orbe check`, `orbe lint` and every run. It never refuses the scene. The run goes on, and the chip does what an unpowered chip does, which is nothing, as on the bench. A user who forgot to power the board learns it from the warning, and a user who runs a board with no supply on purpose can. Its supply pins are the ones its engine model draws from: `VCC` and `AVCC` on the ATmega328P, and `VCC`, which joins every power pin, on the ESP32-S3. `orbe check` and `orbe lint` report it once the scene has no other finding, since a part or a wire that failed may be its supply. A run reports it with the engine's refs, as [diagnostics.md](engine/diagnostics.md#sceneno_supply) says.
- A source is a voltage source or a current source, as a battery, a supply and a USB host are, and it feeds its `p` net. Its `n` does not count, since a USB-serial chip's TX is a source whose `n` follows the chip's own rail.
- Reach is a walk from the supply pins upstream, the way the supply's current comes. It crosses a resistor, a potentiometer, an inductor, a switch open or closed, a relay's contacts, a MOSFET either way, an NPN from emitter to collector and a PNP the other way, a diode or an LED from cathode to anode, a Zener either way, a linear regulator from `out` to `in`, and an op-amp from `out` to `vcc`. A wire or a contact is already one net. It never enters ground. `unsupplied_chips` in `packages/engine/src/topology.rs` holds the walk, so each engine kind decides there.
- The walk never crosses a chip's pins, so a chip fed only through a signal pin's protection diode has no supply. The engine leaves those diodes out, so such a chip stays off. On the Nano with its socket's source removed, the AA pack of `nano-aa-pack` reaches only A0, through its divider: A0 sits at 2.99 V and the 5V rail at 0.3 mV. A walk through chip pins would also reach the CH340's TX source through the 1k into D0, and call every board supplied.
- The message names the chip and its supply pins and says it will not run, as ``` `nano.mcu` has no supply: no source reaches its `VCC` or `AVCC`, so it stays off and its firmware will not run ```. The hint lists the scene part's own pins and the sockets inside it on the nets that would feed it, nearest first, as ``` mate a `usb-cable-mini-b` into `nano.usb`, or feed `nano.5V` or `nano.VIN`: wire the + of a battery or supply that suits that input to one of them, and its - to `nano.GND` ```. A socket is a part inside it that declares `mate` as a socket. A socket that names its usual `plug` is offered as that cable mated into it, first, and any other socket by its kind among the inputs. The list stops at a resistor over 10 ohm, a pull-up rather than an input, and at a net that holds another pin of a chip that runs firmware, such as `RESET`.

## The CLI (Nov 21 2026)
- `orbe nets [scene]` prints each net and the pins on it. A net with no DC path to ground is `(floating)`, except a board net lint leaves quiet, such as an open AREF. A pin on no net is `not connected`. `--json` gives the same lists.
- Human text prints a current where the reply builds it, in A, mA, µA or nA. The digits are the shortest decimal in that unit that parses back to the same value. A current under 1 nA stays in A, in scientific form. A rating's `for … ps` duration prints in ms or s. `--json` keeps the exact number and the same field names. Serial text and words the user wrote stay as they are. Voltages and power stay as the engine reports them.
- `orbe get light`, `orbe get temperature`, `orbe get humidity` and `orbe get pressure` read a world quantity the scene declares, and `orbe get @world.light` reads the same. The value is the one in force at the session's time, so a `get` just after `set` shows the previous value until a `step`. `--json` names `quantity`, `value` and `unit`.
- `orbe set @pot1.position 0.8` turns a live param from then on, and `orbe get @pot1.position` reads it. A value outside the param's bounds is `value`, and a param that is not live is `not_settable`. The page's slider for it sends the same `set`, so the CLI and the page take one path to the engine.
- `orbe set` of a world quantity lands at the session's time and drops that quantity's later scheduled steps. The reply names how many it dropped. A set of the value already in force, with nothing left to drop, succeeds and says so. `press` and `release` of a switch already in that state still fail with `no_change`.
- `orbe press @tp 180 90` puts a finger down on a touch controller at a point in its coordinates, a later press moves it, and `orbe release @tp` lifts it. Each lands at least 10 ms after the controller's report before, so a script's touches sent at once read as a CST816 reports them, and the reply gives `landed_ps`. A press with no point on a touch controller is `usage`, and a point on any other part is `not_settable`.
- `orbe test` lands each `press`, `release` and `set` at the time its line runs, as a bench does. It declares those times to the session before it runs, at `open` and again after each `step --until`, so the engine cuts its steps there and the run equals one with those inputs scheduled. A session from `orbe open` and the page cannot know their next command, so they keep the engine's rule, and an input there can land up to one engine step late.
- A serial byte reaches a session, `orbe test` and the serial trace when its stop bit ends, as on a bench. The end of each stop bit is a stop of its chip, so a step lands there, in a batch run and in a session alike. A byte that ends as the next start bit begins costs no step, and the last byte of a print costs one.
- `orbe search` with no words lists every part a scene can place, grouped by its first category, then the Blocks. A part that only exists inside a board is left out. With words, the search is unchanged.
- `orbe part` adds one line on how the part plugs into a breadboard, derived from its anchors and the hole pitch. A part whose legs cannot sit one to a hole says when two legs would share a strip and short. `--json` is the card, unchanged.
- `scripts/install.sh` gives its downloads a 15 second connect timeout, three tries, and fails a transfer that stays under 1 byte/s for 30 seconds.

## Later
Mates between parts, joints between two parts, importing outside CAD, PCB routing, drawing traces, per-instance placement overrides, and an `orbe lsp` for editors.

## Repo (Oct 31 2026)
One private repo for the whole branch: `orbefab/embedded`, since renamed `orbefab/orbe`. The current sim-engine code moves in first, then maker-sandbox, then the rest (Blocks and skills). The sandbox then builds against the current engine instead of a frozen copy.

## Parts model (Oct 31 2026)
Every part (circuit parts, sensors, dev boards) should eventually have its sim model, specs and 3D model, organized together. An inventory of what exists is the next step.

## 3D models (Oct 31 2026)
The finished models a part needs end up living in this repo with that part.

## Part model scripts (Nov 8 2026)
A part's 3D model is `parts/<id>/model.py`. The script uses build123d and the helpers in `packages/cad`. The 5 mm and 3 mm outlines live once in `packages/cad`; each colour's `model.py` paints its tint. `scripts/model.sh` builds `<id>.glb` and runs the asset step. Rebuild only the parts you changed. The same bytes on every run are proven on Linux x86_64.

## Naming and nesting (Oct 31 2026)
- Parts use generic names (e.g. `uno-board`, `led-5mm`), not brand or product names.
- Everything is a part, and parts can nest.
- ICs (e.g. the 328P) are black boxes: the smallest unit, never broken down further.
- A board is a part built from other parts. To change one, you edit your project's copy of it (see "Catalog and projects").
- Prior art: sim-all-proto ADR 0010 (parts nest) and the layered-sim Uno/Nano composites. Today's sim-engine board example is flat.

## Complete-part order (Nov 2 2026)
The first boards taken to complete (sim, specs, 3D):
1. The nano board, for the first demo (a button and an LED).
2. The uno board.
3. The knob (Guition) as its own separate part, which also happens to use an ESP32-S3. It replaces the plain ESP32-S3 dev board in the order.
4. Then others.

The ESP32-C3 and the original ESP32 come later (sim-engine models only the S3 today).

## Licensing (Oct 31 2026)
- The code is under MIT OR Apache-2.0, at the user's option (Nov 2 2026), the same as `orbefab/sim-engine`.
- Part files here (sim models, specs, 3D) use the same license as the code.
- A third-party file a part carries, such as the ESP32-S3 ROM, keeps its own license. It ships with the upstream license files, unchanged, beside it.
- Third-party CAD keeps its own license (SO-ARM100 Apache-2.0, Adafruit MIT).
- The Waveshare Bus Servo Adapter model has no license and can't go public; it would need our own remodel.

## Parts catalog timing (Oct 31 2026)
The old trigger (a second view, a second shell or ~15 parts) is met, since both web and local visualizers are planned. The catalog is designed in the parts-organization investigation and filled as the engine moves in, starting with the nano board.

## Visualizer shells (Oct 31 2026, framework Nov 2 2026)
A web visualizer (the sandbox) and a local-computer visualizer share one viewer: three.js with React Three Fiber, reusing maker-sandbox's bench.
- Locally it's a browser tab that the session process serves, with the page built into the CLI. Nothing else installs.
- In the sandbox the same page runs the engine's session loop in a Web Worker, compiled to WebAssembly.
- The viewer's world is Y-up in mm. Parts are authored in their own frame, mm with +Z up, and one mapping converts between the two.
- Whole-scene screenshots use an open viewer, or else a Chrome, Chromium or Edge already on the machine.
- The viewer sends input commands only. It can't restart a session. Its edits go to the file that holds what they change (see "Scenes") and show as not simulated until the next open.

## No 2D views (Nov 2 2026)
Parts have no 2D schematic view. The top-down view is a camera on the 3D scene.

## Engine naming (Nov 1 2026)
Inside this repo the simulator is just "engine" (perhaps; may change if it clashes with a visualization engine). `orbefab/sim-engine` isn't renamed; it's archived once its code has moved.
