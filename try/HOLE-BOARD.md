# Move a project from a breadboard to a hole board

A hole board is a board parts are soldered to. On a **perfboard** every hole has its own pad, and nothing joins two pads until you do. On a **stripboard** each row of holes is one strip of copper.

1. Make the board, in columns by rows: `orbe board holes 30x20 --out boards/perf-30x20`, or with `--strips` for stripboard. Holes are named as on a breadboard: rows `a`, `b`, … from the bottom, columns `1`, `2`, … from the left, seen from the parts' side. A stripboard's strips run along a row, so `c1` to `c30` are joined.
2. Copy `scene.jsonc` to a new scene file and put the board in it as a part: `"hb": { "type": "./boards/perf-30x20" }`, with `"hb": { "at": [0, 0, 5] }` in `layout`.
3. Seat each part with `on`, one pin and its hole, as on a breadboard. `rotate` turns it. A hole takes one leg.
4. Join the pins. Name the part's own pins, as the breadboard's nets have them, and you need no holes:
   - `["nano.D9", "r2.a", { "kind": "under" }]` is an insulated wire soldered on the copper side. Any number may meet at one joint, and they may cross.
   - `["r2.b", "led1.anode", { "kind": "bridge" }]` is solder or bare wire over neighbouring pads. The two must be in one row or one column, and it joins **every** pad it passes.
   - A wire with no `kind` is a jumper on the parts' side, and needs a free hole at each end.
5. On stripboard, cut a strip where it joins two things it must not: `"hb": { "type": "./boards/strip-30x20", "cuts": ["c8", "d8 to q8"] }`. A cut takes the copper away at that hole, so nothing is soldered there. A chip with two rows of legs sits across the strips' direction with a cut between its rows on every strip.
6. Check it:
   - `orbe lint new.jsonc`. `scene.shorted` means a strip joins two pins of one part, so cut it.
   - `orbe board same scene.jsonc new.jsonc` says which pins the two scenes join differently. It must say they are the same.
   - Copy the Block's test to `tests/new.test` with `open new.jsonc` as its first command, and run `orbe test`.
   - `orbe board list new.jsonc` is the list to solder from.
   - `orbe open new.jsonc`, then `orbe render --view under --out under.png` shows the copper side, with the board turned over front to back.
