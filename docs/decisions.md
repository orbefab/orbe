# Decisions

A decision holds until a later one, with its reasons, replaces it. Code that predates a decision is removed in the change planned for it, never extended in the meantime, and never removed in an unrelated change.

## Firmware toolchains are not ours (Oct 31 2026)
The engine runs firmware built with any toolchain, and users bring whatever they like. Orbefab never builds its own compiler. The skills recommend existing tools, such as arduino-cli with the board maker's Arduino core.

## Entry points (Nov 1 2026)
- The CLI is `orbe`, and `install.sh` installs it. `orbe` is taken on npm, so a package there, if one ships, is scoped and still installs an `orbe` binary.
- A background process per session holds the simulation, so short commands share state. Headless is the normal case for agents and CI. Headed opens the viewer on the same session, and the person can interact too.
- The simulation pauses between commands by default, and plays, pauses or steps when told. A session stops at 2 hours of simulated time.
- Files are the record. They hold the project file, the scene, part files, tests and the paths of firmware the user built. The live session is the agent's working loop.
- Scenes are data files. No Python scenes at first.
- Tests are command files, `tests/*.test`, with `expect` lines.
- Output is plain text, or JSON with `--json`. [Output](#output-dec-16-2026) says what each holds.
- A recording is for replay and checking only. To continue, rerun the commands on the scene.
- A board with a network stack gets the time of day from the scene's `network.time`, the UTC clock at t = 0, which SNTP answers from. No command sends text to a board's serial.
- Skills work with every agent. A thin stub, installed with skills.sh, points at the CLI, which serves the full skill for its own version.
- orbe is a CLI only. An MCP server comes only if one proves necessary.
- Nothing is kept for compatibility beyond what [Catalog versions](#catalog-versions-dec-16-2026) keeps, and a new major version may change anything.

## No hidden actions (Nov 4 2026)
A command does what it names and nothing in the background. Where `orbe` could guess or quietly fix something, it stops with a clear error that says what happened and what to run instead. A reply carries what concerns its own command (its result, its errors and how to fix them), and nothing unrelated is added to every reply.

## What orbe is for (Dec 16 2026)
orbe is for maker projects. A maker's AI agent builds and tests the project in orbe before the maker buys parts or builds it. Engine work is ranked by what maker builds need. Several boards, motors and mechanics come as maker builds need them.
- Prefer removing a mechanism over adding a check that explains or guards it.
- Do not build heavy code for one Block. Lighten that Block's expectations instead.

## Accuracy (Dec 16 2026)
orbe runs a maker's firmware on simulated parts and checks the build against each part's datasheet. It checks. It does not measure to fine precision. A change may simplify anything, as long as no verdict changes and every held reading stays within the bar.
- **Verdicts are exact.** What the firmware does in pins, serial, screen pixels, LED state and colour, and network frames and their order, given the same analog inputs. Each test's pass or fail. Each warning's kind, part and pin. A warning's start time may move by at most the warning-time tolerance.
- **Held readings stay within the bar.** Voltage and current at the pins, nets and terminals of the scene's parts and at the header pins of boards and modules. Motor speed. Values inside warnings. A net an ADC reads is held tight enough that no Block's printed value changes.
- **Detail has no bar.** The inside of a board or module, edge shapes, ripple, internal capacitor currents. It can still be read.
- The bar, the ADC bar and the warning-time tolerance are measured across every Block and written in [docs/engine/bars.md](engine/bars.md).
- Results are for a typical part at room temperature. No worst-case corners, no temperature range.
- Every number comes from the cited sheet. Where the sheet gives none, the card marks it as an estimate and says what it rests on. An unpowered part does nothing.
- **One model per part kind.** Nothing switches models during a run, and no full-physics twin is kept beside a simplified model. A model lists the circuits it covers. When a scene falls outside them, orbe refuses the scene only when running it would give a wrong verdict. Otherwise it runs the scene and says which part of the circuit is not checked. It never falls back quietly. A part kind with no simplified model runs on the circuit solver. This rule is about circuit and device models. A core's or chip's fast path that gives the same results bit for bit is not a second model, and it keeps its test against plain stepping.
- **Never skip the check** on coil turn-off (flyback), power-on, inrush, a load step on a rail, or bridge dead time. The model behind the check may be simpler when the hard-case pack shows the check fires wherever full physics fires.
- **Edges.** An I2C line is held to the rise time the I2C specification allows for the speed its clock runs at, measured from 30% to 70% of the supply, 0.847 RC. The limit is 1000 ns in Standard-mode up to 100 kHz, 300 ns in Fast-mode up to 400 kHz, and 120 ns in Fast-mode Plus up to 1 MHz (NXP UM10204, the I2C-bus specification, Rev. 7.0, Table 11). Any other clocked line's edge matters when the input takes longer to reach 0.7 of the supply, 1.2 RC, than a quarter of the shortest time between edges of its bus clock, so a data line is held to its clock's gap. An edge past its limit warns, and the warning names the limit. Otherwise the line may run as records. A line no chip clocks is not judged. A run lists such a line as not checked when it is a 1-Wire `DQ`, a single-wire `DATA`, a latch's `RCLK` or `LOAD`, or a clocked data pin with no clock beside it. Other unclocked lines, such as a parallel LCD's, are not listed. A bus's mode is fixed before the run. Only a module without supply puts its messages on the real wires. The load includes a wiring allowance from the scene. A jumper counts the length it gives, or else the distance between its ends in the layout with a slack factor. An end is a hole or the pin of a part the layout places. Breadboard strips count per strip, and PCB traces count from geometry once PCB support exists. The allowance enters only the edge check, never the solver. An edge that passes as wired but would fail with twice its wiring is marked `near`. Each breadboard's card and [the table of wires](engine/diagnostics.md#what-a-wire-adds) show the allowance and its basis.
- **Passive loads.** A bus may run as records past loads that do not read it, disclosed on the card.
- **Unmodelled.** A register, mode or network path orbe does not model is refused loudly or listed in `not_simulated`. Never a quiet zero.
- **Measure the simplest path first.** Before a solver speed-up, measure whether a simpler model meets this rule. An accuracy fix lands even when it slows a scene.
- **A simplified model of a part kind lands only when** (1) the compare tool, in a release build, shows no verdict change and every held reading within the bar against the old model, on every Block and the hard-case pack; (2) it is disclosed on the part's card, in `--json` and in the run's not-checked list; (3) it speeds up at least two Blocks or pack cases, or lets a dropped or held Block ship; and (4) the same PR then deletes the old model. Until the compare tool exists, no simplified model of a part kind lands. A stand-in inside a board or module is not a new model of a kind. It keeps every held reading within the bar, keeps the checks that are never skipped, and is disclosed on the board's card. After that the references are ngspice for the device laws on small circuits, the pack's recorded results, and the bench. A model found wrong is fixed, and its case joins the pack.
- A bug fix may change results when it cites the datasheet, ngspice or a bench capture.
- **The hard-case pack** lives in the repo. Each case names its source, such as a real build, a bench result, a report or a past escape, and joins in its own PR. The ngspice suite stays strict as a test of the device laws, apart from the bar.
- **When this rule is silent,** take the side that keeps every verdict honest to the datasheet. Fail what would fail, warn where unsure, disclose what was simplified, and name in the PR the case the rule did not cover.

## Outside the guarantee (Dec 16 2026)
orbe runs what the maker wired.
- **In spec** means every reading is inside the part's guaranteed range. A **margin case** is outside it and inside the absolute maximum. A **damage case** is past the absolute maximum. A module's own supply that only pull-up resistors lift past its maximum is a margin case too, with the pins that follow it.
- A margin case runs a typical part and warns once per pin per run, with the fix, the odds and the first sign of trouble. It never fails a test on its own, and only `expect no diagnostics` fails on it. The typical value comes from, in order, the sheet's typical value, its graph, a bench measurement named on the card, or the midpoint of the guaranteed limits marked as an estimate.
- The part's card holds the fix and odds text with its sources, and the warning prints the short form. Odds are given only in words a source supports. With no source, the warning says orbe has no data on how often this fails.
- A held reading close to a part's limit is marked `near` in the output and in `--json`, and the run stays clean. The limits are a current, power or voltage rating, the top of an operating range, a supply minimum and a logic input's guaranteed level. A board's own part counts only where the maker's wiring loads or feeds it, such as a supply wired to the board's 5V pin. A passing `expect` compare close to its own threshold is `near` too, unless another line of the test bounds the same reading from the other side to make a range, since a bracket pair has no near band.
- The build sheet lists every margin warning and every near reading under "check these on the bench", with the fix, the odds and the first sign of trouble. It names each fix part the build uses as the part that keeps another in spec, pin by pin, with the shortcut beside it. It names only the pins whose signal runs through the fix part, and none the last test warned on.
- A fix is **free** when it changes only the sketch, a pin, a wire, a jumper or a supply the build already has. It is **small** when it adds one part plus the passives its datasheet requires, such as a decoupling capacitor or a pull-up, or a resistor pair, that the catalog holds and that keeps every check passing at the build's own speed. Anything more is **large**.
- When the maker is buying parts, the agent designs the in-spec build and names the shortcut in one sentence. With parts on hand, or when asked, it builds the shortcut and keeps the warning. It never designs a damage case unasked. Starting from a Block that carries one counts as the maker's scene holding one. When the maker's scene holds one, it says so first, with the fix. It never hides or silences a warning.

## Disclosure (Dec 16 2026)
orbe says what it simplified or did not check, where it matters, and never on every run.
- A part's card lists every simplification and gap. The site shows them in a section collapsed by default. `orbe part` prints a board's inner notes by title, `--notes` prints them whole, and `--json` carries what the text carries.
- What holds for every part, such as room temperature, is said once and not on each card.
- A run shows a note only next to a result a simplification affects, plus at most one line, such as "3 things not checked in this scene", with the command that lists them, `orbe sheet --only bench`.
- The build sheet carries the full "check these on the bench" list once, before buying.

## Verdicts (Dec 16 2026)
The simulation reports, and never stops on a warning. `expect` lines judge behaviour, and warnings are judged once per build, by who can fix them.
- Each warning code states its group in the generated warning list.
  - A **build problem** is one the scene or the firmware can fix, such as no supply, a short, a floating input, a protocol error, a miswired link or damage.
  - An **orbe limit** is something orbe does not model or support, such as a register, an instruction, a setting, a clock, or a feature of a chip whose bus write the model drops. A code never mixes a maker's mistake with an orbe limit, so `chip.protocol` holds only rules a build can break, and `chip.unmodeled_feature` holds what orbe leaves out.
  - A **margin** warning is a margin case.
- A test fails on a failed `expect`, on a solver error, or on a build problem that is neither accepted in the scene nor expected in that test. A solver error stops the run.
- An orbe limit never fails a test, and `expect no diagnostics` does not fail on one. The test passes as "not fully checked" and names the limit. A run that an orbe limit ends reads `STOPPED (orbe cannot run this)` and exits 1, apart from a failure.
- A margin warning passes and goes under "check on the bench".
- Some codes check several rules, such as `chip.protocol`. A test and an accept name the rule there, as `expect warning chip.protocol config_in_normal @mod.u` and `"rule": "config_in_normal"`, so accepting one mistake never hides another. orbe refuses either without its rule and gives the line to write.
- `expect warning <code> @<pin>` passes when that code fires on that pin in that test, and fails when it does not. It covers that test only. `expect no diagnostics` stays as an optional strict line.
- A deliberate build choice is accepted in the scene, on the part, as `"accept": [{ "warning": "<code>", "pin": "<pin>", "why": "<reason>", "up_to": "<bound>" }]`. Each entry names one code and one pin, with a reason. The pin is what the code warns about. That is the pin itself, a quantity such as `backlight.i`, a child part or a pin of the part a part's warning names, or a pin on the net `net.floating` names. An entry covers that pin as its part joins it, never a pin the scene wires to it. `up_to` is optional, and a reading past it is a new problem. An orbe limit cannot be accepted. `orbe check` refuses an unknown code, a pin the part lacks, a name the code's warnings are never about and an empty reason.
- A part accepts, with the same `accept`, only a warning about its own internal design that no wiring can change. Such a warning shows on the part's card, on the build sheet and as one marked line in the verdict, and it leaves the verdict clean. A warning the maker's wiring causes follows the rules above. A module whose vendor rates a supply that its inner chip's sheet forbids states the vendor rating on its card and does not accept the warning. A maker who follows the vendor gets the damage warning and may accept it in the scene with that reason.
- An accepted warning is never silent. It prints marked `accepted` when it fires in a session, has its own line in the verdict and is listed at the top of the build sheet. A verdict with a warning the scene accepts never reads clean. An acceptance no run raised is reported, never failed.
- The verdict names each catalog part the project edited since it was published. A verdict that names one never reads clean. Editing stays allowed and is never refused.
- `clean` means every output was checked. An output is what a person sees, hears or feels a part do. It is a light, each colour or pixel of one, a screen or its text, an angle, a speed, a tone or a contact. One that no `expect` or `step --until` read keeps the verdict from reading clean, and the first line names it, as in `no problems found, led1 never checked`. A pin's voltage reads no part, a backlight is not its screen, and a part the maker turns or presses is an input. A catalog board's own LEDs never count, and those of a board the project keeps itself do. A board's screen and addressable LEDs count once the sketch wrote to them. An LED on a catalog module, such as `imu.led`, only says the module has power or repeats its input, so it does not count, and a test may still read it. A light in a module of the project's own counts. `expect warning` reads no part. An input no test drove is named and does not stop clean. One that a test drives on a line after the one it stopped at is not named. A test fails for neither.
- The first line says how long the scene ran in simulated time. A board whose sketch no test ran long enough to start makes the verdict read "not fully checked" and is named.
- A wired part with no engine model makes the verdict read "not fully checked", whatever its card's `not_simulated` note says. A part that is only mechanical or only joins its pins, such as a header, a standoff or a breadboard, does not. Its file says so with `"joins_only": true`, or it has no pins. Nor does a part nothing is wired to whose card has that note. A module of the project's own that simulates only some of itself reads "not fully checked" too, when a part inside it has no model or a wired pin of it leads to nothing. A catalog board's card already says what the board leaves out.
- A part from outside a catalog, such as one made with `orbe part copy` or one in `parts/` that `orbe.jsonc` does not record, is listed as a project part by its path, with how many of its values and of the parts inside it are estimates. It does not keep the verdict from reading clean.
- The verdict states a plain fact that breaks no limit when a maker needs it. An LED that never lit and only ever saw reverse voltage is one, and a pin the sketch drove with nothing wired to it is another. It gives no cause and does not stop clean.
- The verdict shows an accepted warning with its rule, what the run saw and the maker's reason side by side.
- `orbe test` ends with one build verdict. It lists problems, accepted warnings, what to check on the bench and what was not fully checked, and an exercise line names the inputs no test drove and the outputs no test read. `--json` and the test record give each of those as a field. The verdict names the orbe and catalog versions and the hashes of the scene, parts and firmware it judged, so anyone can rerun it. The verdict is saved as a test record keyed by content hashes. `orbe sheet` opens with the verdict from the last record and says which run it came from. `orbe check` and the close of a session print a one-line count.
- The live page shows the result of the last test, and never as passed when that test did not finish or the project changed since.
- No warning blocks a test without a way out. A new check in an orbe update may fail a test when the build really has that problem, and the release notes say so.

## Speed (Dec 16 2026)
- A Block finishes its own tests inside the step limits, 30 s for a live step and 120 s in a test, on the CI runner, or it does not ship.
- Real time on the CI runner is the comfort bar. A Block below it still ships, and its card shows its measured speed as a plain fact, such as "plays at 0.84x real time", never as a slow label. A speed that reads 1.00x, from 0.995 up, is real time. A `step`, a `play` and an `orbe test` run that fall below it print their speed, in a Block or not. It is a speed bug to fix.
- No Block has a speed exemption. Each Block keeps a regression floor, its session's speed measured on the CI runner, and a drop past it fails. A new Block gets its floor from timing runs of the code that ships, on any branch. It passes CI until then.
- Slow never changes a result at a given simulated time. A run the machine starved never ends as an orbe bug before it has worked as long as it would on an idle machine, and it says it was starved. `play` runs in slow motion, and the viewer shows the speed. `orbe test` reports a wall-time timeout as a timeout, not as a failed check.
- Too slow is a reason to look for an allowed simplification, never to break [Accuracy](#accuracy-dec-16-2026). The agent never changes the maker's circuit or firmware to make orbe faster.
- A slow Block gets a lighter test, not heavy code. Its test still checks what a maker would see, and its sketch stays the maker's starting point.

## Output (Dec 16 2026)
- The default output is what the agent needs for its next step. Everything else is one flag or one command away, and the output says which.
- No default output passes 8,000 characters. Skills are exempt, since an agent loads them on purpose, and so are `--json` and `orbe test`'s report, which a program reads whole. Output that would pass it, such as a long step's events, goes to a file. The output prints its start, each warning and error in the rest, and the path.
- A big artefact, such as a screen image, goes to a file, and the output prints its path.
- Output uses scene names only. No engine names, no picoseconds and no pins inside a board, unless asked.
- Analog readings have three significant digits and a unit, as [The CLI](#the-cli-nov-21-2026) says.
- Each thing is said once. A hint shared by several errors, or a warning shared by several copies of a part, prints once.
- A failure brings its cause. A failed `test`, `expect` or `step --until` prints the warnings and readings that explain it.
- Cut output says how to get the rest.
- `--json` carries the same facts as the text, as fields. `refs` is always a list of scene names with no `@`. More comes from the same flags, such as `--sources`, `--notes`, `--all` or `--edges`, never by default.
- A flag asks for more of the same answer. A different question or a different reader gets its own command.

## Images and the build sheet (Dec 16 2026)
- `orbe sheet` writes one Markdown build sheet from the scene. It holds the parts list with buy links and the number of jumper wires, what a hand needs to build it, a power summary and the bench checklist. `--only parts|wiring|power|bench` prints one section, and `--json` carries the same facts. It holds no build steps, since their order and words are the agent's.
- `orbe render` draws a PNG of a running session's layout as the viewer shows it on a dark page with the Grid background, on the CPU in orbe itself, the same bytes on every run. `--view iso|top|front`, `--focus @part`, `--labels parts|holes|pins|none` and `--pieces see|solid|hide|cut` choose what it shows. `orbe sheet --pictures <folder>` draws the layout and the wiring at rest and links them in the sheet. The renderer stays out of the site's WASM.
- Build instructions are a page the agent writes. orbe gives the facts and the pictures, and the agent decides the steps, their order and the words. So orbe has no page format and no page check of its own.
- What a hand needs comes from the scene, the part files and the parts' anchors: each leg and wire end by its hole, how to tell the legs apart, which way a part faces, each wire's colour, the rails, the power, the live metal tabs and what loads the program. It says when a shop link shows another value than the scene uses. Pins the scene joins by a `contact` or a `trace` are told of as touching, apart from the wires. It says when it does not know what marks the pins of a part on loose wires. It names holes with column 1 on the left and row a at the bottom, and a rail as `bottom + rail`, never by its letter. A test rebuilds each Block's circuit from this text alone.
- `orbe draw` draws one picture of the scene at rest, aimed at the parts, wires and holes it is given. It never moves a wire, so it says when one hides another, and names each label it had no clear place for. It takes the names `orbe sheet` prints, and `orbe render` stays the picture of a running session.
- `orbe pack` puts a page's style and pictures inside one HTML file. It takes only files inside the page's folder, and refuses a script, a reload, a `<base href>` and what would need a network or a second file. A Content-Security-Policy in the packed file lets a browser load only the pictures and the style inside it, so what the reader of the page misses still asks for nothing. `--start` writes a first page and its style, and never writes over a file.
- The parts list takes a row for each value a part is bought by, the value of each param the part requires, such as a resistor's resistance. A buy link on such a row shows the part at one value, as an example. A supply feeds only the pins its source's `p` net reaches, through the supply's own passives.

## Catalog versions (Dec 16 2026)
- A published version never changes. Before 1.0.0, a rebuild starts the catalog again from main. Old versions retire, and an older orbe is told to update.
- Before 1.0.0, a 0.x release promises no compatibility. The catalog is rebuilt when a release needs it.
- At 1.0.0 the catalog is rebuilt once more. A release from 1.0.0 on never builds on the catalog of one before it, and `scripts/registry.sh` holds to that.
- From 1.0.0 on, the catalog keeps every published version. A new major version of orbe gets a new catalog at a new address, and the old catalog stays at its own, so an older orbe and its projects keep working.
- Every 1.x reads every part file, scene and test that 1.0.0 reads, a maker's own parts too. An engine model keeps its name, its pins and its fields, and a field or key a later 1.x adds is optional. [Parts of your own](parts.md) says it for users, with the rules for a 3D model.
- Each release takes every Block version that orbe 1.0.0 or a newer one installed, with the part versions it was published with, and runs `orbe check` on it. A Block that no longer checks holds the release, and so does a catalog with no Block to check. No check replays an old Block's tests or runs an old orbe against the catalog. [Registry](#registry-nov-8-2026) says what a site deploy stores.
- A Block's `firmware/NOTICE` cites the current address and repository.

## Telemetry (Dec 16 2026)
- The registry counts its requests on the server, by path kind, record name and orbe version, with no IP address read.
- orbe counts installs anonymously, with no ID and no connection of its own. Requests to the official registry carry the OS, the architecture, the command, whether it runs in CI and which coding agent runs it, each from a closed list. Once a calendar week, outside CI, the index request also carries how long ago the install first reached the registry, in four buckets. CI is read from the presence of known variables, never their values. For the agent, orbe reads the text of `AI_AGENT`, matches it against known names and sends only the name it matches, or `other`. Without a known `AI_AGENT`, a known vendor variable that is set and not empty names the agent.
- `DO_NOT_TRACK` or `ORBE_NO_COUNT` set to anything but `0` or an empty value, or any `ORBE_REGISTRY`, turns it off, and then orbe's requests are what they were before the count. The first run that counts says so once, with a link to the Privacy section of Docs, which lists every value. This is the one thing orbe adds to a command that the command did not ask for.

## Platforms (Dec 16 2026)
orbe runs on Linux x86_64 and arm64 and on macOS arm64. Windows is not supported yet. [Releases](#releases-dec-16-2026) says how macOS is checked at each tag.

## Cores and chips (Dec 16 2026)
- orbe writes its own cores and chip models, with circuit-level pins, inside the core and chip split. It does not adapt chip models from other emulators.
- A chip model is measured by running the same firmware in orbe and on a real board, or in another emulator, and comparing the results. Running a real chip in lock-step over JTAG is one way.

## A flag before the command runs it (Nov 22 2026)
`orbe --json open` runs `open`, the same as `orbe open --json`. A flag may come before the command name. A repeated flag that the command takes once counts once. `--help` and `--version`, and their short forms, still come first.

## Parts (Nov 4 2026)
- A part is one real physical object, defined in one file, `part.jsonc`. Every field is optional except `format`. A part may have an engine model, children (`parts`, `wires`, `layout`), both or neither.
- `format` names the shape of the file and changes only when that shape changes. A new part, or a new version of one, needs the orbe of the release that publishes it, and the record's index row names it. A published record keeps the orbe it was published with. So a record never names an older orbe than it needs, and an orbe one release behind is told to update for each part and Block the newer release first publishes, even one it could read. An older orbe picks the newest version it can read, or says to update orbe. [Part formats](registry.md#part-formats) lists the shapes, generated from the code.
- A part with no model that only joins the wires that reach its pins, such as a pin header, says so with `"joins_only": true`. `orbe check` then asks it for no model.
- `registry.jsonc`'s `unlisted` names the parts `orbe search` and the site's parts list leave out. A part file's `listed` field is ignored, so hiding a part changes neither its record nor its format.
- A scene is not a part. We ship parts only.
- A param is a number, a bool, a choice or a file. A choice picks a named set of values and may tint the 3D model. A choice can also be an open connection, such as solder pads nobody has soldered. Nothing flows through it, and wires can still go to its pins. The part file writes it as `"model": null`. A param never changes pins or shape. Variants that share one fit take a choice. A variant whose readings or ratings differ is its own part.
- A part with children passes a param to a child with `{ "param": "<name>" }` on the child, as a prop passes through a component. The whole value passes, with no arithmetic for now.
- A module's jumpers are part settings, set by default as the module ships. A pin wired against a fitted jumper gets the real pin fight and a warning.
- Catalog parts name the real object in `real` (maker, part number, datasheet), and every model value cites its source. A value the sheet does not give is an estimate, and its source says what it rests on. The card face shows the values, with an "est." mark on each estimate. Each value's basis sits in a Sources section, collapsed by default on the site and printed by `orbe part <id> --sources`. Sources stay in the published files.
- A part's files live in its folder. A file param's `default` names one, as a path relative to the part file. A file every copy of a chip needs, such as a ROM, ships inside orbe with its licence, so projects never carry it and runs stay offline. A file only an example uses is not part of an installed part.
- A project reads only inside its own folder, the project root, which orbe finds by looking upward for `orbe.jsonc`. With no `orbe.jsonc` above it, the scene's own folder is the root. An absolute path, a `..` that steps out and a link that leads out are refused, with a hint to copy the file in. A link that stays inside is followed. A Block reads its parts from the `parts/` beside `blocks/`, and each of those reads only inside that `parts/`. orbe opens each name in a path without following links, which needs a Unix system, so elsewhere a scene does not read these files from disk. The exact walk, the file limits and `orbe test`'s paths sit in comments beside the code and its tests.
- A file param reads its file as text, UTF-8 into the model as a string, or as a blob, bytes handed to the engine beside the netlist with their sha256. An SD card's is a folder, `"as": "fat32"`, whose files orbe writes as a FAT32 card at the start of each run. A folder that links put there twice is refused, since such links can make a card without end. A run never writes back into the folder.
- A part states its readings, such as a light state, a digit, a pitch or a colour. Each reading's thresholds and promise sit on the part's card, which `orbe part` prints, and its exact rule sits beside its code with its tests. A value reading prints as a value, such as `rgb(255,0,0)`, since a word that starts with `#` is a comment on a command line.
- `joints` say what moves, such as a button's plunger, and `controls.press` names the joint it drives. Joints between two parts come later.
- A param with `"live": true` changes while a session runs, as a person turns a potentiometer's knob. The part file says so, not the session. A live param is a number or a bool. A live number has both bounds, or none and a `step`, as an encoder's detent count. It sets a field the engine changes in place, such as a potentiometer's `/position`. A joint that turns or slides `by` a param follows it. `"spring": true` on one that turns between two ends by a live param says it goes back to the middle when a hand lets go, as a joystick does, and `orbe check` refuses it on any other joint. Only a drag in the viewer reads that, so a `set` holds until the next one.
- Versions are three numbers. A value corrected to what the datasheet says, or to what a real part measured where the datasheet gives no value, may fail a test that passed, in any version of a part, a patch included. The versions it corrects always get a notice that says so. Nothing else in a patch or minor version changes a passing test.
- A notice is one sentence about a version already published, such as a rating that was wrong. `registry.jsonc` gives it, the version's index row carries it, and `orbe add`, `orbe update` and `orbe part` print it, in text and in `--json`. A notice on a part inside a board or a Block shows with the one that holds it. The record itself never changes.
- A session reads `serial`, `network`, `world`, `wifi` and `digit` by a meaning of its own, such as `@left.serial`, and `bluetooth` is kept for 1.x. No part of a scene, no part inside a part, no pin and no param takes one of them. A reading may be named `digit`, which is how a part states the digit it shows. `label`, `note`, `name`, `id`, `mount` and `orbe` are kept for keys a scene may put on any part, so no param takes one of them.
- An engine kind that replays a list of records drives orbe's own tests. No part file can name one.
- Parts that share an engine model, such as two packages of one chip, each hold a copy of its values. A check keeps the copies equal.

## Catalog and projects (Nov 4 2026)
- The catalog is a registry of static files. It holds an index, one record per part or Block version, and each file by its hash. `orbe` reads it itself.
- `orbe.jsonc` at the project root marks the project, and every command finds the root by it. It gives the oldest orbe that reads the project, as `"orbe": "1.0.0"`, and each part added, with its version and published hash. `orbe add` and `orbe update` write that version from what the parts need. Every command that works in the project reads the file by the same rules before anything else, and refuses one it cannot read with the same message. It reads that version before any other key, and an older orbe says to update. An unknown key says a newer orbe may read it, and no message says to remove the file. It does not record the Block a project started from. `orbe add` in a folder without one creates it there. A Block brings its own scene, so `orbe add <block>` installs into the folder it runs in, or `-C`'s, and starts an `orbe.jsonc` there, never writing into a project above it. A project nested in another that way is a project apart, for `orbe add`, `orbe update` and `orbe close --all`. `orbe add` and `orbe update` write its part list, and `orbe update` and `orbe part` read it. `orbe check` and `orbe open` use nothing of the list, and `orbe test` uses it only to name edited parts in the build verdict. Nothing refuses an edit through it. Several scenes or boards per project, toolchain settings and anything a run depends on stay out of it until a Block needs them.
- `orbe add <id>…` downloads the newest parts, and the parts they use, into `parts/<id>/`. A part a board is built from is nested at `parts/<board>/parts/<dep>/`, and a board updates as one unit. `orbe add <id>@<version>` pins a part's version. A part already there at the same version is reported and nothing is written. A folder there that `orbe.jsonc` does not list is recorded when its files are those of a published version, and nothing is written to it. A part already there at another version is `part_exists`. A name only a newer catalog holds gets "this needs a newer orbe". `--diff` shows the changes before anything is written.
- `orbe update --diff` with no part named lists each part with a newer version and each copy edited since it was published, and writes nothing. `orbe update [part]` replaces a copy with its newest version only when the copy still matches its published hash. With no part named, it replaces each such copy and names each edited copy it leaves. A part named whose copy was edited stops it, it shows what differs, and `--force` replaces it. `--diff` shows the changes first and needs no `--force`. A version only a newer orbe reads is named and never offered. `parts/<id>` and every path these commands read stay inside the project root, and a link that leads out is refused.
- `orbe add`, `orbe search`, `orbe part` and `orbe update` fetch. `orbe check`, `orbe open` and `orbe test` never do. A missing folder is `part_missing`, and the hint is the `orbe add` command that downloads it.
- The copy is the project's. Editing it is allowed and never refused. `orbe check`, `orbe open` and `orbe test` read `parts/<id>/` as it is. `orbe part` says "edited since published", `orbe update --diff` lists it, and `orbe update` shows the diff and needs `--force`. The normal way to change a part is `orbe part copy <id> <new-name>`, which makes a project-local part the scene names as `./<new-name>`. The build verdict names each catalog part edited since it was published, as [Verdicts](#verdicts-dec-16-2026) says.
- The hash of a part's published files is the folder hash a registry record stores. The GLB is published. A fresh clone holds every part it downloaded and can check them offline.
- Parts from other catalogs would be named `@<registry>/<id>`. `orbe` reads the official catalog only and refuses that form. Third-party catalogs, and hardening against a hostile one, wait until a second catalog exists. The project-folder confinement in [Parts](#parts-nov-4-2026) stays.
- 3D models live in plain git, in the part's folder.

## Blocks (Nov 8 2026)
- A Block is a small circuit that works: a board, parts, firmware and tests. `blocks/<id>/` holds `block.jsonc`, `scene.jsonc`, `firmware/`, `build/`, `tests/` and `README.md`.
- `block.jsonc` holds what a Block's catalog card needs from the Block itself: `format`, `block` (its id, the folder's name), `version`, `title`, `summary`, `board`, `tags` and `license`. It does not list parts, since the scene names them.
- A Block commits no part copies. A folder that holds `block.jsonc` is a Block, and the reader resolves each id its scene names from the `parts/` beside `blocks/`, when the folder above `blocks/` holds `registry.jsonc`, as a registry's source does. A Block anywhere else, such as one downloaded on its own, reads no `parts/`, so it never reads above its own folder, and each id it names is missing with a hint to remove `block.jsonc`. A Block in this repo then always runs the parts of the commit it sits in, so a part change that breaks a Block fails that commit's checks.
- A Block is self-contained. Its sketch and the licences that image carries sit in `firmware/`. The scene names each image at the path `arduino-cli compile --output-dir build` writes, so a build overwrites the shipped image. The path works in the Block and after it is installed.
- If a project ignores `build/` in git, a fresh clone fails `orbe test` with `firmware_missing` until it builds, which is the honest result.
- `orbe add <block>` installs a Block into a project. It copies the parts the scene names into `parts/`, as `orbe add <part>` does, then writes `scene.jsonc`, `firmware/`, `build/`, `tests/` and `README.md`. A part folder already there is `part_exists` and the command writes nothing. `block.jsonc` stays behind, so the installed project is not itself a Block.
- `orbe add` never merges a Block into a scene. A project that already holds a different `scene.jsonc`, or any other file the Block brings, is refused before anything is written, and the hint installs into an empty folder. A file already there with the Block's bytes is kept when the part folders are not there yet. When those folders are already there, the command is `part_exists` and names the folders to remove, then the same `orbe add`.
- Parts and Blocks share `orbe add`, so a Block id is never a catalog part id. A test fails when one is both, and one word names one of them.
- A Block has a version, like a part. `orbe add <block>` installs the latest version. Naming a version is refused, and the hint is the bare id.
- A Block's registry record lists every part its scene runs, at the versions in the same build. The build does not run the Block's tests. In this repo `scripts/check.sh` runs them against the parts of the same commit.
- A Block is a proven starting point for the maker. It uses the in-spec fix when the fix is free or small, and its README names the common shortcut. It may carry a margin warning only when the fix is large. It never accepts a damage warning, and carries one only when the part's maker documents that wiring and the in-spec fix is large. Its test expects the warning, and its README gives the fix. [Outside the guarantee](#outside-the-guarantee-dec-16-2026) defines these terms.
- A Block's build verdict holds no problem.
- If the fix part is not in the catalog yet, it is added in the Block's launch PR, and the Block does not ship the shortcut in the meantime.
- [Speed](#speed-dec-16-2026) says when a Block is fast enough to ship.

## Registry (Nov 8 2026)
- A tool in the repo builds a registry from any folder of `registry.jsonc`, `parts/` and `blocks/`. It is not a command, since only a registry's keeper needs it. The code is the `orbe-registry` library, and the cards come from `orbe-scene`, the same as `orbe part` prints.
- `registry.jsonc` names the registry, such as `@orbefab`, and its homepage, and the index carries both, so an index says which registry it is wherever it is mirrored or merged.
- Item types are `part` and `block`.
- Every record sits at `<id>@<version>` and never changes once served, and its files sit at `files/<sha256>`. Hash dedupe is the only optimisation. A record has no `usedBy`, since that grows with the registry.
- Every published record is stored. A site deploy adds only the new release's records and never rebuilds an old tag. [Catalog versions](#catalog-versions-dec-16-2026) says how long a version stays.
- The index and every record carry `"format": 1`. Clients ignore fields they do not know, and removing or changing a field raises the format, so the schemas allow fields they do not name.
- A field with no value is left out, never `null`.
- A dependency is `[@<registry>/]<id>@<version>`, though the build writes only bare ones today, so a parser written now reads cross-registry dependencies later.
- The URL template has one `{name}`, in its last path segment. A client fills it only with `index` and takes every other URL from the index and the records.
- Records stay camel case, and `orbe part --json` stays snake case. [registry.md](registry.md) gives the exact mapping and a test converts every catalog part both ways.
- A project holds one folder per part id it adds, `parts/<id>/`, and nests the parts that part is built from inside it. `orbe add` downloads the latest version from `@orbefab` at `https://orbefab.com/orbe/r/{name}.json`. [registry.md](registry.md) is the client contract.

## Scenes (Nov 4 2026)
- A scene is its own kind of file, usually `scene.jsonc`. Its keys are `format`, `$schema`, `parts`, `wires`, `layout`, `ground`, `nets`, `sim`, `world` and `network`. It has no `pins` or `params`, and no file can use a scene as a part.
- Scenes and part files are JSONC: JSON plus `//` comments and trailing commas, nothing more. A file may carry a `$schema` key, which `orbe` ignores. No schema file is generated.
- An instance has a `type` (a catalog id, or a `./` path to a part of your own), its params, and an optional `not_simulated` reason.
- `wires` lists pin pairs, such as `["nano.D2", "btn1.a"]`, and `orbe` works out the nets. Every wire has a kind. `jumper` is the default and is drawn. `trace` (copper on a board) and `contact` (two pins touching, such as a leg in a breadboard hole) are not drawn. Drawing traces comes later.
- Infrared light needs no wire. A remote in a scene reaches every infrared receiver in it, as in a room.
- `layout` sits in the parent, keyed by name, with `{ "at": [x, y, z], "rotate": [rx, ry, rz] }` in mm and degrees. The rotation is about the parent's fixed X, then Y, then Z, URDF's order. In a scene, `on` plugs a part into a board's holes in place of `at`, as [Breadboards](#breadboards-nov-8-2026) says, and `mate` puts a part's connector into another's, as [Connectors](#connectors-dec-3-2026) says.
- A net takes the name of its smallest label. A hole never names a net. The ground net is named `GND` when the scene's `nets` does not give that name to another net. Otherwise it keeps the name it already has, such as `nano__GND` when `nets` uses `GND` for another net, or the name the scene gave this net. A scene can name nets in `nets`, such as `"GND": "nano.GND"`. A circuit that shares nothing with the scene's ground has its own ground, and every reading in it is against that.
- Nested names flatten for the engine by joining with `__`, so `@nano.D13` is the net `nano__D13`. Names may not contain `__`.
- A part with no position is placed by the viewer for drawing only. The viewer writes no file.
- Two scenes in one project keep separate sessions.

## Checking (Nov 4 2026)
Checking a scene and running it are separate.
- `orbe check` reads the files: do they describe a valid circuit? `orbe open` runs it first.
- `orbe check` prints each error, then each warning, such as a part with no position or an unconnected pin. Only an error fails it. It includes the engine's static checks, such as a floating net.
- A part lists the pins its design leaves open in `open`, such as `"open": ["AREF"]` on a board. `net.floating` is left out for the net of one of those pins while no scene wire reaches it and every other pin on the net, other than a hole, belongs to that part or a part inside it. A hole that only seats that pin, with nothing else in its strip, does not reach the net. A scene wire, another part's pin, or a wire to a hole on the net still warns. The netlist lists those nets in its own `open`, so a run of the netlist alone leaves them out too.
- A part that holds both a source and a chip, such as a board, runs with nothing wired to it, so lint does not call it unconnected. The rule reads the engine model kinds, not part names.
- `warning[scene.unconnected]` is a build problem only where the wiring alone proves it. That is a part of the scene with a supply or a ground pin that nothing outside the part joins, or a supply rail that nothing joins to a source of any kind. `orbe check` and every test report it. The part's own resistors and LEDs feed nothing, a part with another way in that is wired, such as a board on USB, is quiet, and a pin that does the same job as a wired one is quiet too.
- Every other missing supply or ground is a walk that found no way in, and a sound build may have a way the walk does not know. So `orbe check` warns of it, `orbe test` states it as a `seen` line, and it never fails a test or stops `clean`. The walk crosses up to 1 kohm outside a part, so a shunt or a filter feeds and a pull-up does not. A GPIO, straight or behind such a resistor or a diode, feeds and sinks a part, and an op-amp's output may be a part's ground. A battery with exactly one lead wired, and two circuits on two supplies that share two or more signals with no ground found between them, are named the same way. When one signal alone joins them, it is a build problem. The text gives what orbe found, not a cause.
- A module with no chip in it is judged by the names of its pins, which [netlist.md](engine/netlist.md#fields) lists. Any other open pin is a lint alone.
- A run that cannot start prints the build problems and the missing supplies and grounds first, since one of them is often why.
- Runtime diagnostics come only from `run`, `step` and `test`.
- `orbe open` shows type errors and the engine's static warnings.

## Breadboards (Nov 8 2026)
- Every hole of a breadboard is a pin with one lead, named as the board prints it. Which holes are joined is data, in the part's `holes` field, `{ "depth": 8, "strips": [["a1", "b1", "c1", "d1", "e1"], …] }`. The reader joins a strip's holes as it joins a part's own traces. A board with split rails lists each half as its own strip. The card lists a board's holes and rails.
- A hole names no net, and a net that reaches no engine pin is never written. So empty holes add nothing to solve and no lint warnings, and a Block's netlist is the same bytes on a breadboard as wired directly.
- A part plugs in through `layout`, with `"r1": { "on": { "a": "bb.d25" } }`. `on` takes one hole, and the named pin's leg goes into it. Every other leg follows from the part's own anchors and must land in a hole too, so an agent writes one hole name. `rotate` turns the part about Z on the board. Each leg must sit within 1 mm of its hole's centre, as a lead flexes. A leg longer than the hole is deep raises the part. Each leg's pin then joins its hole as a `contact` wire does.
- `on` needs a board with `holes` and an `at`, and the board turns about Z only. A part takes `on` or `at`, not both, and nothing plugs into a part that is itself plugged in. A pin on two or more legs goes in by its lowest lead. A label on two leaf pins names no one hole, so `on` refuses it.
- `orbe check` fails a leg in the centre channel or off the board, a leg more than 1 mm from its hole, two leads in one hole, and a hole or pin the part lacks. The error names the leg and the hole, and the hint offers the free holes in that strip or a quarter turn that seats the part. Two pins of one part in one strip is the `scene.shorted` lint warning.
- Jumpers stay `wires`, as `["bb.c1", "bb.c25"]`, drawn from hole to hole. A jumper may end on a pin off the board.

## Connectors (Dec 3 2026)
- A connector part declares its connector in `mate`, as `"mate": { "kind": "usb-mini-b", "as": "socket", "at": [x, y, z], "rotate": [rx, ry, rz] }`. `kind` names the connector, `as` is `plug` or `socket`, and `at` and `rotate` give the mate frame in the part's frame, zero when left out. The frame's origin sits on the mating face and its +Z points the way the other half comes in. A socket may name its usual plug with `"plug": "<part id>"`, which only hints use.
- A scene mates a part with `"usb": { "mate": "nano.usb" }`. orbe places the mated part so the origins meet, the Z axes face each other and the Y axes agree. Each pin then joins the target's pin of the same name, as a `contact` wire does. The target may sit at its `at` or on a breadboard, and the mated part follows it.
- `orbe check` refuses a mate whose kinds differ, two plugs or two sockets, a second plug in one socket, a part with `at`, `rotate` or `on` beside `mate`, a part or a target with no `mate`, a target whose scene part has no position or is itself mated, and a pair that shares no pin name. Only a scene mates. A part's own children are placed with `at` and `rotate`.
- A mated part has a position for lint, and its body inside the target's scene part is no overlap.
- A board's USB socket holds no supply. USB power is a cable part mated into it, which holds the host port as a 5 V source that gives at most 1 A, as a port's power switch does, and warns past the 500 mA USB allows. Each cable's card says what it leaves out.
- A board with no cable has no supply unless the scene wires one, so `orbe check` warns `scene.no_supply` and the hint offers the cable.

## Supply (Dec 3 2026)
- A chip that runs firmware whose supply pins reach no source is `warning[scene.no_supply]`, from `orbe check` and every run. It never refuses the scene. The chip does what an unpowered chip does, which is nothing, as on the bench. Its supply pins are the ones its engine model draws from. `orbe check` reports it once the scene has no other finding, since a part or a wire that failed may be its supply.
- A source is a voltage source or a current source, and it feeds its `p` net. Its `n` does not count.
- Reach is a walk from the supply pins upstream, the way the supply's current comes. The walk never enters ground and never crosses a chip's pins. The engine leaves out a signal pin's protection diode to the supply, so a chip fed only through one stays off.
- The message names the chip and its supply pins and says it will not run. The hint lists the scene part's own pins and sockets on the nets that would feed it, nearest first, with a socket's usual cable first.

## Motors (Dec 8 2026, changed Dec 16 2026)
- A motor's model keeps its winding, back-EMF, inertia and friction, so its inrush, its flyback and its speed are held readings within the bar.
- Each constant comes from the motor's sheet or a stated measurement. A figure the sheet lacks, such as inductance, inertia or iron loss, is an estimate, as [Parts](#parts-nov-4-2026) says.

## The CLI (Nov 21 2026)
- A command that is gone names the one that does its job, runs nothing and exits with 2, in every 1.x. Test files keep every line 1.0.0 reads, `snapshot` too.
- `orbe check --nets` prints each net with its scene pins, and a breadboard strip as a range. `--all` adds the pins inside boards, and `--nets <net>` prints one net. A net with no DC path to ground is `(floating)`, except a board net lint leaves quiet, such as an open AREF. A pin on no net is `not connected`.
- Text prints an analog reading to three significant digits with a unit, and to as many more as tell it from the threshold it is compared to. A current takes A, mA, µA or nA. A time prints to three digits in ms or s, and never coarser than a whole ms. `--json` gives the full number, and `expect` compares it. Counts, ADC codes, the edges `--edges` lists, the time an input lands and a time inside a command to run print exactly. Serial text and words the user wrote stay as they are.
- `orbe get light`, `orbe get temperature`, `orbe get humidity` and `orbe get pressure` read a world quantity the scene declares, and `orbe get @world.light` reads the same. The value is the one in force at the session's time, so a `get` just after `set` shows the previous value until a `step`. `--json` names `quantity`, `value` and `unit`.
- `orbe set @pot1.position 0.8` turns a live param from then on, and `orbe get @pot1.position` reads it. A value outside the param's bounds is `value`, and a param that is not live is `not_settable`. The page's Inputs card row for it sends the same `set`, so the CLI and the page take one path to the engine.
- `orbe set` of a world quantity lands at the session's time and drops that quantity's later scheduled steps. The reply names how many it dropped. A set of the value already in force, with nothing left to drop, succeeds and says so. `press` and `release` of a switch already in that state still fail with `no_change`.
- `orbe press @tp 180 90` puts a finger down on a touch controller at a point in its coordinates, a later press moves it, and `orbe release @tp` lifts it. Each lands at least 10 ms after the controller's report before, so a script's touches sent at once read as the controller reports them, and the reply gives the time it landed in ms. A press with no point on a touch controller is `usage`, and a point on any other part is `not_settable`.
- `orbe test` lands each `press`, `release` and `set` at the time its line runs, as a bench does. It declares those times to the session before it runs, at `open` and again after each `step --until`, so the engine cuts its steps there and the run equals one with those inputs scheduled. A session from `orbe open` and the page cannot know their next command, so they keep the engine's rule, and an input there can land up to one engine step late.
- Serial text is one port's own. `serial contains "x"` passes when the text one port sent holds it, and never on bytes of two ports joined. `@left.serial contains "x"` reads the ports of that part alone. Text names the board, or its port, only when the scene has another, and `--json` always gives both.
- A serial byte reaches a session, `orbe test` and the serial trace when its stop bit ends, as on a bench. The end of each stop bit is a stop of its chip, so a step lands there, in a batch run and in a session alike. A byte that ends as the next start bit begins costs no step, and the last byte of a print costs one.
- `orbe get @usb.i` reads a quantity of a part with no engine part of its own, such as a cable, from the one engine part inside it. A part with several inside, such as a battery, names the one to read, as `@bat.cell.i`.
- `orbe search` with no words lists every part a scene can place, grouped by its first category, then the Blocks. A part that only exists inside a board is left out. With words, it lists the parts, then the Blocks, each under its heading. `--json` gives each hit's id, title and kind.
- `orbe part` adds one line on how the part plugs into a breadboard, derived from its anchors and the hole pitch. A part whose legs cannot sit one to a hole says when two legs would share a strip and short. A board's card lists each inner `not_simulated` note by title, and `--notes` prints them whole. `--json` is the card without sources or file hashes, and `--sources` adds the sources.
- `step` never cuts its events, and raw edges come with `--edges`. `get` of a screen prints a summary, `--out` writes it as PNG, `.screen` or `.rgb565`, and `--art` prints it as text. `snapshot --json` leaves bitmaps out. Warnings group by part and kind, in scene names and ms.
- `play`, from the CLI or in the browser, keeps real time on a scene the engine keeps up with. A tick that comes late is made up over the ticks after it, at most 4 ms more each and 64 ms in all, so the simulated time since `play` never passes the wall time, a slow engine still plays in slow motion, and a command waits at most about one tick. Pacing decides only how much time runs per wall second, never what a reading at a given time says.
- `scripts/install.sh` gives its downloads a 15 second connect timeout, three tries, and fails a transfer that stays under 1 byte/s for 30 seconds.

## Releases (Dec 16 2026)
- A release comes when a planned milestone is done, not on a schedule.
- A release that adds a part, a Block, a format or a feature is a minor. A fixes-only release between milestones is a patch. `scripts/next-version.sh` lists what changed since the last tag, and the maintainer picks the number from that list before the version bump.
- A by-hand check runs only when the code it covers changed. `scripts/release-checks.sh` prints which ones. CI on main covers every other check.
- The Mac check is the release workflow's macOS build, which runs `scripts/check-release.sh` and the Block tests on a hosted macOS runner at each tag, and the macOS archive's checksum and attestation.
- Card pictures are drawn from main before the tag, so nothing about the pictures follows a tag.

## Later
Joints between two parts, importing outside CAD, PCB routing and drawing traces, per-instance placement overrides, an `orbe lsp` for editors, and more boards, chosen from usage data. Several scenes or boards in one project. Catalogs from others, named `@name/part`. Adding a Block's parts into an existing project. A scaffold for a maker's own part. Importing projects from other tools. Part spread and temperature. Each waits until a real build needs it.

When the viewer edits a scene, an edit goes to the file that holds what it changes, and the viewer asks first if that file is used more than once. A hash over every project file read guards the write, and a hash over the netlist says whether the simulation is current.

## Repo (Oct 31 2026)
One repo, `orbefab/orbe`, holds the engine, the CLI, the viewer, the parts, the Blocks and the skills, so the viewer, the parts and the Blocks always build and run against the engine of the same commit.

## Parts model (Oct 31 2026)
A part's engine model, its specs and its 3D model live together in its folder, `parts/<id>/`.

## Part model scripts (Nov 8 2026)
A part's 3D model is `parts/<id>/model.py`. The script uses build123d and the helpers in `packages/cad`. Shared outlines live once in `packages/cad`. `scripts/model.sh` builds `<id>.glb` and runs the asset step. Rebuild only the parts you changed. The same bytes on every run are proven on Linux x86_64.

## Naming and nesting (Oct 31 2026)
- Parts use generic names (e.g. `uno-board`, `led-5mm`), not brand or product names.
- Everything is a part, and parts can nest.
- ICs (e.g. the 328P) are black boxes: the smallest unit, never broken down further.
- A board is a part built from other parts. To change one, copy it with `orbe part copy`, as [Catalog and projects](#catalog-and-projects-nov-4-2026) says.

## Licensing (Oct 31 2026)
- The code is under MIT OR Apache-2.0, at the user's option (Nov 2 2026).
- Part files here (sim models, specs, 3D) use the same license as the code.
- A third-party file orbe or a part carries, such as a chip ROM, keeps its own licence. It ships with the upstream licence files, unchanged, beside it or in orbe's third-party notices.
- A board's files transcribe connectivity, values by role and measured positions. They copy no drawing, text or logo.
- Third-party CAD keeps its own license. A model with no license does not ship, and its part takes a model of our own.

## Viewer (Oct 31 2026, framework Nov 2 2026)
The local page and the site share one viewer, `packages/viewer`: three.js with React Three Fiber.
- Locally it's a browser tab that the session process serves, with the page built into the CLI. Nothing else installs.
- On the site the same viewer runs the session in a Web Worker, compiled to WebAssembly.
- The viewer's world is Y-up in mm. Parts are authored in their own frame, mm with +Z up, and one mapping converts between the two.
- The scene build runs once, in Rust (Dec 18 2026). The session works out where each part draws, its colours, what lights and turns it and each jumper's route, and sends that in the `scene` message. The viewer only draws it and poses each frame, so every page draws the same scene.
- The viewer sends the CLI's own commands: `press`, `release`, `set`, `play` and `pause`, which change the session, and `get` and `snapshot`, which only read it. It can't restart a session, and it writes no file.

## No 2D views (Nov 2 2026)
Parts have no 2D schematic view. The top-down view is a camera on the 3D scene.

## Engine naming (Nov 1 2026)
Inside this repo the simulator is the engine: `packages/engine`, the crate `orbe-engine`.
