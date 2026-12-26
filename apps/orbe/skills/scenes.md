# orbe: scenes

Load this to write a scene, lay it out on a breadboard, keep parts in `parts/`, read a rating warning, or find what orbe does not simulate. `orbe skills get core` has the check loop and one scene that works. `orbe part <id>` prints a part's pins, params, ratings, seating and what it leaves out.

## Keys

A scene is JSONC, which is JSON plus `//` comments and trailing commas.

- `format` is `4`. A scene that says `1`, `2` or `3` reads the same way.
- `parts` names each instance. `type` is a part id or a `./` path to a part folder of your own. Other keys are that part's params. `"not_simulated": "<why>"` keeps a part for drawing only, and a wire to it is `error[not_simulated]`. `accept` lists the warnings on it the maker chose, as `orbe skills get testing` says.
- `wires` pairs pins, as `["nano.D2", "btn1.a"]`. Wired pins join into nets.
- `nets` (optional) names a net by one of its pins, as `"GND": "nano.GND"`. The ground net is `GND` unless `nets` gives that name to another net. Every other net takes its smallest pin that is not a breadboard hole, with `.` written `__`.
- `layout` (optional) seats, places and mates parts, as below.
- `ground` (optional) is a pin on the ground net, as `"ground": "bb.X1"`, when no board names one.
- `sim` (optional) is `{ "max_step": "1ms" }`. The engine's largest step is 10 ms by default.
- `world` (optional) is the room, the same for every part. Each quantity is a number, or `{ "initial": 25, "steps": [{ "at": "2s", "to": 30 }] }`.
- `network` (optional) is the Wi-Fi access point and the servers behind it. Load `orbe skills get wifi`.

| Quantity | Unit | Range | Default |
| --- | --- | --- | --- |
| `temperature` | degC | -40 to 125 | 25 |
| `humidity` | %RH | 0 to 100 | 50 |
| `light` | lx | 0 to 100000 | 300 |
| `pressure` | Pa | 30000 to 110000 | 101325 |

`orbe set light 50` changes a world quantity from then on, and `orbe get light` reads the value in force.

A part name starts with a letter and then takes letters, digits and `_`. It may not contain `__` or end in `_`. `i`, `v`, `p`, `ib`, `ic`, `id`, `iin`, `iout`, `rpm`, `pin`, `logic`, `usart` and `net` are taken.

A param is a number with an optional prefix and a unit, such as `"10k"`, `"100n"` or `"1ms"`. It can also be a choice by name, or a path from the scene's folder, such as the firmware. A capacitor starts at the circuit's DC solution, and `"initial": "0"` starts it at 0 V.

## Parts and Blocks

`orbe add <id>…` writes the newest version of each part into `parts/<id>/`, with the parts it uses inside it, and records its version and hash in `orbe.jsonc`, the file that marks the project's folder. `orbe add <id>@<version>` pins a version, and `--diff` prints what it would write. `check`, `open` and `test` read each copy as it is and never use the network. The build verdict names each copy edited since it was published. `orbe skills get parts` says how to make a part of your own, or change one.

`orbe outdated` lists each part with a newer version and each copy edited since it was published. `orbe update` replaces each copy that has a newer version and no edits, and names each edited copy it leaves. `orbe update <id>` on an edited copy stops and prints the diff, and `--force` replaces it. `orbe part <id>` reads the project's copy first and says when it was edited.

`orbe add <block>` writes the Block's parts, `scene.jsonc`, `firmware/`, `tests/`, `README.md` and `orbe.jsonc` into the folder it runs in, or `-C`'s, never a project above it. That folder is a project of its own. `orbe add` writes nothing when a folder, a scene or a different file is already there, and the hint says what to remove. `orbe add`, `orbe part`, `orbe search`, `orbe outdated` and `orbe update` need curl and the network. Each error they print has a hint.

## Layout

Place every part in `layout` so `orbe lint` reports no `scene.unplaced`, `scene.overlap` or `scene.covered_hole`. On a bad seating, `orbe check` hints a hole and a rotation that fit.

`orbe render` draws a session's 3D view into a PNG. `--view top --labels holes` names the hole each wire end goes into, and `--focus @<ref>` frames one part. `orbe draw` draws the parts and wires you name with no session.

A wire takes a colour as a third item, as `["bb.a12", "bb.W11", { "color": "#d12b2b" }]`. Use red `#d12b2b` to the + rails and black `#161616` to the - rails. Give a wire's real `length`, as `{ "length": "60cm" }`, when the maker's wire runs longer than the layout shows. A wire drops no voltage at any length. The edge check counts each wire's capacitance, and holds an I2C line to the I2C spec's rise time for its speed. A jumper with no `length` counts its ends' distance in the layout times 1.5, or 10 cm times 1.5 when an end has no place.

Copy a Block's layout. `nano-relay-led` bridges the rails and puts a module beside the board. `uno-button-led` puts a board beside a breadboard. `devkitc-gy-bmp280` seats a sensor next to a DevKitC-1.

A hole is a pin, as `bb.c12`, and `orbe part <breadboard>` prints its holes and strips. Rows `a` to `e` sit on one side of the channel and `f` to `j` on the other. `W` and `Y` are the + rails and `X` and `Z` the - rails. Read a hole with `orbe get @bb.a12`.

Give the breadboard or a board beside it an `at`, `[x, y, z]` in mm, and a `rotate` in degrees. Seat each part that has leads with `on`, naming one pin and its hole. orbe seats the other leads from the part's shape. `"rotate": [0, 0, 90]` turns the part a quarter turn first. A seated part sits on the board's top. A leg longer than a hole is deep stands the part up.

A pin on two or more legs goes in by its lowest lead, and `orbe part` lists each pin's leads. Naming the hole another of its legs would land in moves the whole part. A pin on legs of two parts, such as the Nano's `GND`, names no one hole, so `on` refuses it.

`"usb": { "mate": "nano.usb" }` plugs a cable into a board's socket. orbe puts the plug in the socket's mouth, wherever the board sits, and joins each plug pin to the socket's pin of the same name. A board's sockets hold no supply, so a board with no cable and no wired supply warns `scene.no_supply`, and its hint names the cable that fits. The cable takes no `at`, `rotate` or `on`.

`at` alone only draws a part, and its leads join no hole. When a leg lands in a hole it does not join, `orbe lint` warns `scene.unplaced` and the hint seats it.

A lead in the channel, off the board, between holes or in a taken hole is an error. A hole holds one lead or one wire end. The hint names a fit, or the free holes in that strip. Two pins of one part in one strip warn `scene.shorted`.

This is the core example on a breadboard.

```jsonc breadboard.jsonc
{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-400" },
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "btn1": { "type": "tactile-switch-6mm" },
    "r2": { "type": "resistor-axial", "resistance": "10k" },
    "r1": { "type": "resistor-axial", "resistance": "220" },
    "led1": { "type": "led-5mm" },
  },
  "layout": {
    "bb": { "at": [0, 0, 0] },
    "nano": { "on": { "D13": "bb.d1" } }, // D2 lands in j11, 5V in a12, GND in a14
    "usb": { "mate": "nano.usb" },
    "btn1": { "on": { "a": "bb.f22" }, "rotate": [0, 0, 90] }, // a's lead 1 in f22, its lead 2 in e22; b in f20 and e20
    "r2": { "on": { "a": "bb.b22" }, "rotate": [0, 0, -90] }, // b lands in X22, the - rail
    "r1": { "on": { "a": "bb.d25" } }, // b lands in d29
    "led1": { "on": { "anode": "bb.c29" } }, // cathode lands in c30
  },
  "wires": [
    ["bb.a12", "bb.W11"], // 5V to the + rail
    ["bb.a14", "bb.X14"], // GND to the - rail
    ["bb.a20", "bb.W20"], // btn1.b to 5V
    ["bb.j11", "bb.j22"], // D2 to btn1.a
    ["bb.c1", "bb.c25"], // D13 to r1.a
    ["bb.a30", "bb.X29"], // led1.cathode to GND
  ],
}
```

```console
$ orbe add breadboard-400
...
$ orbe check breadboard.jsonc
breadboard.jsonc: ok, 7 scene parts, expanding to 23 engine parts, 36 nets, ground GND
...
```

## Ratings

`orbe part <id>` prints each rating and whether it is a peak or a filtered mean or RMS, and `orbe part <id> --sources` adds what each rests on. A peak warns on any sample over it. A sustained rating warns when its RMS or mean filter passes it. A load switched on far over a sustained rating is listed at once as over now, with how long it may hold. Over now uses a 2 ms average, so a PWM load under the rating on average stays quiet. `--json` marks it `data.now`. A lasting warning ends with how long it lasted. `expect no diagnostics` fails on any of them.

An LED wired to a pin with no series resistor draws far past its rating and pulls the pin's level down.

A USB cable's host supply is rated 500 mA peak, and a load past that warns on the cable's host source. `orbe get @usb.i` reads the current the cable gives, which is negative while it supplies. A wire from 5V to GND is `net.short`.

An LED's `brightness` is its average current over the last 20 ms, or since t = 0 when the session is younger. `orbe part` prints the current each state needs. `step` lists a new state once it has held 2 ms, and `step --until` stops where the average crosses. Right after that, `i` is the full current and `brightness` still lags. `step 20ms` fills the window. Under PWM, `brightness` reads the duty. A value near a threshold can read either state.

`@led1.color` is the colour an addressable LED last latched, as `rgb(r,g,b)`.

## Warnings

`orbe lint` prints each `warning[<code>]` with a `hint:`. Warnings never fail it. `orbe check` and `orbe lint` also print `scene.no_supply` when a chip that runs firmware has no supply. The chip stays off. They print `scene.shorted`, `scene.led_no_resistor` and an open supply or ground pin's `scene.unconnected`, which fail a test as build problems, and `scene.no_model`, an orbe limit. `orbe open` and `orbe snapshot` list these with `net.floating` and `scene.no_supply`, and `expect warning` finds them.

| Code | What it means, and what to do |
| --- | --- |
| `scene.led_no_resistor` | An LED joins two driven nets with no series resistor. Put one in series. |
| `scene.no_model` | A part has no engine model and no `"joins_only": true`. Use one with a model, or tell the user. |
| `scene.unconnected` | A part's supply or ground pin has no wire, or its rail no source. Wire it. In lint alone, orbe found no way to one, a part has no wire, or a small part an open pin. |
| `net.floating` | A net has no DC path to ground. Fix it when a part reads that net. |
| `scene.unplaced` | A part has no `layout`, or `at` puts a leg in a hole it does not join. Seat it with `on`. |
| `scene.shorted` | Two pins of one part share a strip. Turn the part a quarter turn. |
| `scene.footprint` | A part does not match the pads it is soldered to: a leg ends off its pad, a pin sits on a pad the design calls something else, or a pad with copper is left empty. Check the part, turn it, or name each pin's pad in `on`. |
| `scene.covered_hole` | A body covers the hole of a wire end or lead, or a wire names a leg in its hole. Use a free hole in that strip. |
| `scene.idle_wire` | A wire joins what a strip already joins. Leave it out. |
| `scene.overlap` | Two placed parts overlap. Move one so their bodies clear. |
| `scene.part_file` | A part's files do not agree. Fix what it names. |

A run warns `rating.current`, `rating.power`, `rating.voltage` or `rating.temperature` when a part passes its sheet. `rating.supply_low` is a supply that sat between 0.1 V and its minimum. `rating.supply_reversed` is a supply pin below ground. Swap its wires. `chip.input_level` is a driven input held between its guaranteed low and high. The part switches at the typical points `orbe part` shows. `regulator.current_limit` is a regulator at its limit. `mosfet.body_diode` is a MOSFET reversed past its body diode's voltage. `chip.supply_cycling` is a chip's supply turning it on and off in under 10 us, sixteen times in a row, so add capacitance.

## Not simulated

`orbe part <id>` lists what a part leaves out, and for a module or a board also what each part inside it leaves out, under that part's ref, such as `mod.u1` for a chip inside a module. A wire to a pin the engine does not simulate is `error[not_simulated]`, and the message says why. Wire another pin. orbe also leaves out USB, serial into the chip, the chip's clamp diodes, a switch's force and travel, and part tolerances.
