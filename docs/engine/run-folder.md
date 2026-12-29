# Run folder

`orbe-run run <netlist.json> --out <dir>` writes four files. A rejected netlist writes the same four files. A transient run adds `traces/`, and `traces/logic.vcd` when a chip in the netlist has logic signals. An NE555 has them, and so do an ATmega328P, an ESP32 and an ESP32-S3. It adds `traces/serial.csv` when a chip has a USART, as an ATmega328P and an ESP32 do, or a console, as an ESP32-S3 does, `traces/i2c.csv` when a chip has a TWI, as an ATmega328P does, `traces/link.csv` when a chip can send records of its own, as an SPI replay, an ESP32, an ESP32-S3 and a `ws2812` that feeds another do, `traces/display.csv`, one `traces/display-<part>.<format>` and one `traces/display-<part>.png` for each display part, an `st77916`, an `ssd1306` or an `sh1106`, `traces/leds.csv` when a `ws2812` is in the netlist, and `traces/network.jsonl` when the netlist has a `network`.

```text
<dir>/
  manifest.json
  netlist.json
  diagnostics.json
  observations.json
  traces/
    index.json
    time.u64
    analog.f64
    envelope.f64
    logic.vcd
    serial.csv
    i2c.csv
    link.csv
    display.csv
    display-<part>.<format>
    display-<part>.png
    card-<part>.blocks
    leds.csv
    network.jsonl
```

Each JSON file is pretty JSON with a two-space indent and a trailing newline. `manifest.json` uses the field order in the example below. Keys inside a diagnostic `data` object are alphabetical. Observation keys follow ref order.

## manifest.json

```json
{
  "run_format": 0,
  "netlist_format": 0,
  "engine_version": "1.2.0",
  "input": {
    "file": "netlist.json",
    "sha256": "<lowercase hex sha256 of the input bytes>",
    "bytes": 904
  },
  "seed": 0,
  "created_at": "2026-10-17T06:38:31Z"
}
```

`run_format` versions this folder, and `engine_version` is the workspace package version, the release that wrote the folder. The current values are 0 and `1.2.0`. [Run format](#run-format) says which changes move `run_format`.

`netlist_format` is the input's `version`, when it reads as an unsigned integer. That holds when the engine rejected the input, so `version: 2` records 2. It is `null` when no such integer could be read.

`input.file` is the name inside the folder. `input.sha256` and `input.bytes` describe the input bytes. For `packages/engine/tests/circuits/divider/netlist.json` the length is 904.

`blobs` follows `input` when the netlist names a [blob](netlist.md#blobs), and is absent otherwise, so a folder whose netlist names none has no such key. It lists each blob in part order, and in each part's field order, with the `rom` of an `esp32` or an `esp32s3` before its firmware. An entry is `{ "role", "sha256", "bytes" }`, and a flash region's adds `offset` after `bytes`. `role` is `elf` for an `esp32s3` part's `firmware.elf`, `rom` for either chip's `rom`, and `flash` for each region of its `firmware.flash`, in the netlist's order. `packages/engine/tests/circuits/esp32s3-blink` writes:

```json
  "blobs": [
    {
      "role": "elf",
      "sha256": "36f33508452c63a7527edff29db0da3e534714c5737c660a441a1c056effe3aa",
      "bytes": 3800
    }
  ],
```

When parsing fails, `blobs` is absent. The folder copies no blob. A rerun from the folder alone fails with `netlist.blob`, so it names the blob folder, as in `orbe-run run <run>/netlist.json --out <new> --blobs packages/engine/tests/circuits/esp32s3-blink/blobs`. A rerun from `packages/engine/tests/circuits/esp32s3-blink/netlist.json` finds the `blobs` folder beside it. No engine example commits the ROM. `packages/scene/rom` holds it, and `packages/engine/scripts/blobs.sh` copies that file into its cache when the cache lacks it. A rerun of `packages/engine/tests/circuits/esp32s3-hello` passes the folder that script prints, as in `orbe-run run packages/engine/tests/circuits/esp32s3-hello/netlist.json --out <new> --blobs "$(packages/engine/scripts/blobs.sh)"`.

`seed` is the netlist seed. When parsing fails, `seed` is `null`.

`created_at` is UTC, RFC 3339, at a whole second. It is the last field.

## netlist.json

This file is a byte-for-byte copy of the input.

## diagnostics.json

A JSON array of diagnostics, in the order defined in [diagnostics.md](diagnostics.md). An empty list is `[]`.

## observations.json

A successful operating point is one object under `op`. That object maps each ref to a number. Keys follow the ref order in [netlist.md](netlist.md). A netlist that declares a world quantity adds `#world.<quantity>`, its value at t = 0, in the quantity's unit.

The divider in [netlist.md](netlist.md) writes:

```json
{
  "op": {
    "#net.gnd": 0.0,
    "#net.vin": 5.0,
    "#net.vout": 3.333333331111111,
    "#r1.i": 0.001666666668888889,
    "#r1.v": 1.666666668888889,
    "#r1.p": 0.0027777777851851855,
    "#r2.i": 0.0016666666655555556,
    "#r2.v": 3.333333331111111,
    "#r2.p": 0.005555555548148148,
    "#v1.i": -0.001666666673888889,
    "#v1.v": 5.0,
    "#v1.p": -0.008333333369444446
  }
}
```

Numbers are serde_json's shortest round trip of an f64. `-0.0` is written as `0.0`.

The solve stamps 1e-12 S from every net to ground. That term puts `#net.vout` about 2e-9 V under 10/3 V. The test bound is 1e-8 relative. The three part powers sum to 0 within 1e-9 W. The difference is the power in that conductance.

A transient writes `end_ps`, then `op`, then `switches`. `end_ps` is the last time the run solved, in picoseconds. It equals `stop_ps` exactly when the run reported no error. `op` is the operating point at t = 0, the same object an `op` run writes. `switches` maps each switch ref to every contact edge before `end_ps`, nominal and bounce, in time order. A switch with no edges has an empty list. `packages/engine/tests/circuits/rc-switch` writes:

```json
"switches": {
  "#sw1": [
    { "t_ps": 1000000000, "state": "closed" },
    { "t_ps": 31000000000, "state": "open" }
  ]
}
```

A netlist whose chips have logic signals adds `logic` after `switches`. It maps each logic ref to a summary of that signal up to `end_ps`. Every chip signal is listed, inputs included, so an agent can check whether and when each comparator flipped. An NE555 input's level is what its comparator reads, and OUT's is the level the latch drives. An ATmega328P's signals are its watched pins, each the level that pin reads, and `VCC` while brown-out is fused on, which is low while the supply holds the chip in brown-out reset ([netlist.md](netlist.md#refs)). A pin the firmware drives reads the level its drive makes, from the picosecond of the drive's stop. An input reads its level from the picosecond its threshold is crossed, which is where the core takes it. A drive change or a source jump at exactly `stop_ps` is not in the run, since no restart runs there ([engine.md](engine.md#chip-events)).

| Key | Meaning |
| --- | --- |
| `initial` | The level at t = 0. |
| `final` | The level after the last change. |
| `count` | How many changes the signal made after t = 0. |
| `first_ps` | The time of the first change, or `null` when `count` is 0. |
| `last_ps` | The time of the last change, or `null` when `count` is 0. |

Levels are `low` and `high`, so the first change is to the level opposite `initial`, and the last is to `final`. Every change is in `traces/logic.vcd`, which the summary is computed from. `packages/engine/tests/circuits/ne555-led` writes, abridged:

```json
"logic": {
  "#u1.logic.out": {
    "initial": "high",
    "final": "high",
    "count": 10,
    "first_ps": 626234627965,
    "last_ps": 3842809045627
  },
  "#u1.logic.reset": {
    "initial": "high",
    "final": "high",
    "count": 0,
    "first_ps": null,
    "last_ps": null
  }
}
```

The ATmega328P example in [netlist.md](netlist.md#atmega328p) toggles PB5 at cycles 4, 104, 204 and 304 of its 16 MHz crystal, 62,500 ps each, and writes, abridged:

```json
"logic": {
  "#u1.logic.PB5": {
    "initial": "low",
    "final": "low",
    "count": 4,
    "first_ps": 250000,
    "last_ps": 19000000
  },
  "#u1.logic.PC6": {
    "initial": "high",
    "final": "high",
    "count": 0,
    "first_ps": null,
    "last_ps": null
  }
}
```

The engine writes no period, duty or frequency. Which edges count, and whether the first cycle does, are the scenario's choice. The mean period over the falling edges of OUT, read from the VCD, is:

```python
def edges(vcd, ref):
    """[(t_ps, "low" | "high")] after t = 0 for one logic ref."""
    ids, out, at, scope = {}, [], 0, None
    for line in open(vcd).read().split("\n"):
        w = line.split()
        if w[:2] == ["$scope", "module"]: scope = w[2]
        elif w[:1] == ["$var"]: ids[w[3]] = f"#{scope}.logic.{w[4]}"
        elif line.startswith("#"): at = int(line[1:])
        elif line[:1] in ("0", "1") and ids.get(line[1:]) == ref and at > 0:
            out.append((at, "high" if line[0] == "1" else "low"))
    return out

falls = [t for t, level in edges("run/traces/logic.vcd", "#u1.logic.out") if level == "low"]
period_s = (falls[-1] - falls[0]) / (len(falls) - 1) * 1e-12
```

A netlist with a display part adds `displays` after `logic`. It maps each display part's name to its state at `end_ps`. `kind` is the part's kind, `width` and `height` are its pixels, and `format` is how its frame memory file holds a pixel. `flags` holds `display_on`, `inverted`, `reset`, which is whether its reset pin reads low, and `sleep`. The controller's own settings follow `flags` as integers, each by its name. An `st77916` has `madctl` and `colmod`, those registers. A `co5300` has them and `dbv`, its brightness from 0 to 255, and `glass_x` and `glass_y` as an `st7789` has. An `st7789`, an `ili9341` and a `gc9a01` have `madctl`, `colmod` and `lcmctrl`, and `glass_x` and `glass_y`, the frame memory column and row of the glass's first pixel. One whose `glass` sets `flip_x`, `flip_y` or `inverted` also has `glass_flip_x`, `glass_flip_y` and `glass_inverted`, each 0 or 1. `lcmctrl` stays 0 on an `ili9341` and a `gc9a01`, which have no such register. `width` and `height` are the glass's, a window of the frame memory. An `ssd1306` has `contrast`, `entire_on`, `addressing`, `start_line`, `offset`, `multiplex`, `segment_remap`, `com_scan`, `com_pins` and `charge_pump`, as [netlist.md](netlist.md#ssd1306) says. `addressing` is 0 for horizontal, 1 for vertical and 2 for page mode, and `entire_on`, `segment_remap` and `com_scan` are 0 or 1. An `sh1106` has `contrast`, `entire_on`, `start_line`, `offset`, `multiplex`, `segment_remap`, `com_scan`, `com_pins` and `dc_dc`, the byte after `ADh`, as [netlist.md](netlist.md#sh1106) says. It has page addressing alone and no charge pump, so it has neither `addressing` nor `charge_pump`. `registers` is how many registers hold a stored last write, at most 256. `brightness` is the last duty its backlight pin took, as `duty` of `steps` at `hz`, or `null` before the first and after a record that releases the pin. `image` is its frame memory file and `sha256` that file's SHA-256 in lowercase hex. `packages/engine/tests/circuits/st77916-replay` writes:

```json
"displays": {
  "lcd1": {
    "kind": "st77916",
    "width": 360,
    "height": 360,
    "format": "rgb565",
    "flags": {
      "display_on": true,
      "inverted": false,
      "reset": false,
      "sleep": false
    },
    "madctl": 0,
    "colmod": 85,
    "registers": 4,
    "brightness": null,
    "image": "traces/display-lcd1.rgb565",
    "sha256": "371c18ddc4bcc728db49b5919fea8cfa7d6f3a0469fe75b5fc2a8a9fe34e15cb"
  }
}
```

A netlist with a `ws2812` adds `leds` after `displays`. It maps each chain's name to its colours at `end_ps`. `kind` is `ws2812`, `count` is its LED count, `order` is `grb`, and `pixels` is one `[green, red, blue]` per LED, LED 0 first, each channel an integer from 0 to 255. A chain that never latched is still present, with every pixel `[0, 0, 0]`. `packages/engine/tests/circuits/ws2812-replay` writes one chain of 13:

```json
"leds": {
  "ring": {
    "kind": "ws2812",
    "count": 13,
    "order": "grb",
    "pixels": [[0, 16, 32], [1, 17, 33], [2, 18, 34], [3, 19, 35], [4, 20, 36], [5, 21, 37], [6, 22, 38], [7, 23, 39], [8, 24, 40], [9, 25, 41], [10, 26, 42], [11, 27, 43], [12, 28, 44]]
  }
}
```

A transient ends with `near`, every held reading close to a part's limit, sorted by ref and then by limit. A reading is held while it stays within 0.5% of its size, or of its limit's scale when that is larger, for at least 1 ms, and near when its margin to the limit is within 10% of that scale, as [bars.md](bars.md#the-near-band) sets it. Only the safe side counts, since a reading past its limit warns instead. Each entry is the reading's closest held approach:

| Key | Meaning |
| --- | --- |
| `code` | The warning the limit raises, such as `rating.supply_low` or `chip.input_level`. |
| `limit` | `current`, `power`, `voltage_high`, an absolute maximum, `operating_high`, the top of an operating range such as a supply's recommended maximum, `voltage_low`, `supply_min`, `logic_high`, `logic_low`, `edge`, a line's edge against a quarter of its clock's shortest gap, or `i2c_rise`, an I2C line's rise against the I2C specification's limit for its mode. An edge entry is near when it passes but would fail with twice its wiring. |
| `ref` | The pin, part or quantity, such as `#u1.pin.VCC`. |
| `over` | The pin the reading is measured over, such as `#q1.pin.emitter`. Only a limit between two pins has it. |
| `reading` and `value` | The held reading and the limit, in `unit` and in full. A logic limit is the guaranteed `VIH` or `VIL` in volts. An edge's reading is its slowest edge's time and its value the limit, in seconds. |
| `unit` | `A`, `W`, `V`, or `s` for an edge. |
| `share` | The margin as a share of the scale: the limit, a supply minimum or maximum, the rail margin for a pin's window, or the part's supply for a logic threshold. |
| `t_ps` | Where that hold began. |

`observations.json` holds what the run reached. A rejected netlist, an operating point that failed, and a transient that failed at t = 0 write `{}`. A transient that fails after t = 0 writes `end_ps`, `op`, `switches`, `logic`, `displays`, `leds` and `near` up to the time it reached, the same keys a run that reaches `stop_ps` writes.

## traces

A transient writes a row at t = 0, at every multiple of `grid_ps` before `stop_ps`, and at `stop_ps`. That is `ceil(stop_ps / grid_ps) + 1` rows, fixed by the netlist before the run starts. A row is a probe: one solve from the last accepted step to the row time, which the run never accepts ([engine.md](engine.md#rows)). A row at a time a step lands on is that step. Each row is a solved point. The one exception is a row whose probe fails twice. It is the straight line between the accepted steps around it, and `trace.row_interpolated` names it. The grid never changes the accepted steps, the core stops, `logic.vcd`, `serial.csv`, `observations.json`, or the `solver.*` and `rating.*` diagnostics. Only two things depend on it. A grid past the row cap is refused with `trace.too_large` before the run solves. A row whose probe fails twice adds a `trace.row_interpolated` warning. The steps' tolerance is 1e-5 of each capacitor's swing plus 1 nV. On a step where the change in a capacitor's current reverses the change before it, the 1 nV becomes the larger of 1 nV and the voltage 1 pA moves the capacitor over the step. An inductor's current is held to 1e-5 of its swing plus the larger of 1e-12 A and the current 1 nV across the inductance moves over the step. The voltage an inductor's current error implies is held to 1e-5 of that voltage's swing plus 1 nV. So a small swing is held to its own size ([engine.md](engine.md#accuracy)).

A row is a point sample, and a waveform that repeats with the grid can alias the rows. The envelope is the between-rows read. Each column's minimum and maximum cover the two rows, every accepted step between them and the restart solve at each edge there. A 0 to 3.3 V pulse at 1 MHz drives 100 ohm into 100 pF, a 10 ns time constant. On a 1 us grid every row falls on a rise and holds the level before it, so over 2 ms `#net.out0` spans 6.2e-9 V. Its envelope reads 0 to 3.3 V on every interval after the first. On a 100 ns grid the rows themselves read 0 to 3.3 V. The rating diagnostics are read at every accepted step, and those judged on one instant at every restart solve too. `logic.vcd` is read at every accepted step. Neither is read at a row's probe. `observations.switches` lists every edge at its picosecond. Those are the step-accurate views.

To read a waveform between rows as piecewise linear, set `grid_ps` under a tenth of the fastest time constant you read there. A chord across `h` is off by about `h^2/8` times the waveform's second derivative. For an exponential at a tenth of its time constant that is 1.25e-3 of its swing, and the chord's largest miss is 1.19e-3.

A row at the time of a contact edge, a source jump or a chip event holds the state before it. Later rows show the change. An edge, jump or event at `stop_ps` leaves the last row on the old state. Edges, jumps and chip events are landings for the steps, not rows. A jump at a row time appears in the envelope of the interval that starts at that row. The row holds the old state, and the restart solve after the edge and the accepted steps after it hold the new one, so the interval's range spans the jump. The restart solve's row is a sample, the state just after the edge, so a peak right at the edge that has decayed by the first accepted step after it is still in the envelope. That step is at most 1 ns after a switch edge, a source jump, or a chip's change whose jump exceeds Newton's tolerance on a capacitor or an inductor. After a chip's drive change whose jump is within that tolerance, it is the step the segment wanted, up to `max_step_ps` later, as [engine.md](engine.md#transient-steps) says. A restart at a jump of an ideal source across capacitances is not a sample, as that section says too. A capacitor's current in a restart's row is the voltage across its hold times its capacitance over 1 fs, so it reads to one ulp of that voltage times the same factor. On a 5 V rail 10 uF reads to 8.9 uA, so a quiet rail's capacitor can show about that in an interval with an edge.

`index.json` for `packages/engine/tests/circuits/rc-switch`, with the columns abridged:

```json
{
  "format": 0,
  "rows": 4051,
  "grid_ps": 20000000,
  "stop_ps": 81000000000,
  "end_ps": 81000000000,
  "time": {
    "file": "time.u64",
    "type": "u64le",
    "unit": "ps"
  },
  "analog": {
    "file": "analog.f64",
    "type": "f64le",
    "order": "column_major",
    "columns": [
      {
        "ref": "#net.gnd",
        "unit": "V"
      },
      {
        "ref": "#c1.i",
        "unit": "A"
      }
    ]
  },
  "envelope": {
    "file": "envelope.f64",
    "type": "f64le",
    "order": "column_major",
    "values": [
      "min",
      "max"
    ]
  }
}
```

- `format` is 0. A change that bumps it also bumps `run_format`.
- `grid_ps` and `stop_ps` are the netlist's.
- `time.u64` holds `rows` unsigned 64-bit little-endian integers, picoseconds from t = 0, strictly increasing. Row `k` is at `k * grid_ps`, and the last is at `stop_ps`. After an error the last row is at `end_ps`, which need not be on the grid.
- `analog.f64` holds `rows` IEEE 754 binary64 little-endian values per column, column after column. Column `j` occupies bytes `j * rows * 8` up to `(j + 1) * rows * 8`.
- `envelope.f64` holds one interval per pair of consecutive rows, `rows - 1` of them, as IEEE 754 binary64 little-endian values per column. The intervals' minima come first, then their maxima. Column `j` occupies bytes `j * (rows - 1) * 16` up to `(j + 1) * (rows - 1) * 16`. The first half of that span is the minima and the second half is the maxima. Interval `k` lies between rows `k` and `k + 1`. `time.u64` gives both boundaries. A trace with one row writes an empty file and still has the `envelope` key.
- An interval's minimum and maximum cover its two rows, every accepted step strictly between them, and the row of each restart solve from its first row's time up to its second's. The last interval of a run an error ended also covers a restart at its second row's time. A row's probe is one of those rows, so it is a sample. A located chip event is an accepted step, so it is a sample. A restart solve at the first row's time reads the state just after the edge there, which that row, the state before it, does not. A refused step and a probe locating a chip event are not samples. The envelope has no column list. Its columns are `analog.columns`, in that order.
- `columns` are a subset of the keys of `observations.op`, in ref order. Read them from the index. Today every key of `op` is a column. A net or a `.v` is `V`, a `.i`, `.ib`, `.ic`, `.id`, `.iin` or `.iout` is `A`, a `.p` is `W`, and a `#world.<quantity>` is the quantity's unit, such as `lx`. A world column comes only from a netlist that declares the quantity, so a run without a `world` has the columns it had before the world existed. A world row at a change reads the value from before it, as [netlist.md](netlist.md#world) says. Row 0 holds exactly the numbers in `op`.
- Every value of `analog.f64` and `envelope.f64` is finite. `-0.0` is written as `0.0`.
- There is no header and no compression.
- A chip adds no column. Its pins are nets, which have their columns, and its internal ladder node is not observed.

A netlist whose chips have logic signals adds a `logic` key after `envelope`:

```json
"logic": {
  "file": "logic.vcd",
  "type": "vcd",
  "timescale": "1 ps",
  "signals": [
    { "ref": "#u1.logic.out", "scope": "u1", "var": "out", "id": "!" },
    { "ref": "#u1.logic.reset", "scope": "u1", "var": "reset", "id": "\"" },
    { "ref": "#u1.logic.thres", "scope": "u1", "var": "thres", "id": "#" },
    { "ref": "#u1.logic.trig", "scope": "u1", "var": "trig", "id": "$" }
  ]
}
```

`logic.vcd` holds every change of every chip signal, in Value Change Dump text. `observations.logic` is its summary.

```text
$timescale 1 ps $end
$scope module u1 $end
$var wire 1 ! out $end
$var wire 1 " reset $end
$var wire 1 # thres $end
$var wire 1 $ trig $end
$upscope $end
$enddefinitions $end
#0
$dumpvars
1!
1"
0#
0$
$end
#231119312840
1$
#626234627965
0!
1#
#626234627966
0#
```

The same example's `logic.vcd`, abridged to PB5 and the `$var` lines around it:

```text
$timescale 1 ps $end
$scope module u1 $end
$var wire 1 % PB4 $end
$var wire 1 & PB5 $end
$var wire 1 ' PC0 $end
$upscope $end
$enddefinitions $end
#0
$dumpvars
0&
$end
#250000
1&
#6500000
0&
#12750000
1&
#19000000
0&
```

- One `$scope module` per chip, in part order. Each signal's `$var` name is its bare name, in name order. An ATmega328P's run `PB0` to `PD7`, then `VCC` while brown-out is fused on.
- Identifiers are base 94 over the printable characters from `!`, by signal index in ref order, least significant first.
- `#0` with `$dumpvars` holds the levels at t = 0. Then one `#<ps>` line per time with a change, its changes in signal order.
- Times are integer picoseconds. There is no `$date` and no `$version`, so the file has no clock read and no float.
- After an error the file keeps the edges up to `end_ps`, like the rest of `traces/`.

A netlist with a chip that has a USART adds `serial.csv`. An ATmega328P has one, `USART0`. An ESP32-S3's USB Serial/JTAG console counts as one, `USB_SERIAL_JTAG`, and its three UARTs count as `UART0`, `UART1` and `UART2`, as an ESP32's do. A byte a UART sends or receives is a row under that name. The file holds every serial frame a USART finished, one row per byte, as ASCII with `\n` line ends. `index.json` has no key for it, because its header names its columns. `packages/engine/tests/circuits/atmega-analog-serial` prints `512\r\n` three times, and its file starts:

```text
t_ps,part,usart,byte
254062500,u1,USART0,53
1294062500,u1,USART0,49
2334062500,u1,USART0,50
3374062500,u1,USART0,13
4414062500,u1,USART0,10
6598062500,u1,USART0,53
```

- `t_ps` is the start-bit time in integer picoseconds, the `TXD` edge in `logic.vcd` when the USART sent the byte. On an AVR that is the first picosecond at or after the oscillator cycle the start bit began. On an ESP32-S3 `t_ps` is that edge. A FIFO write that starts a byte on an idle line changes the pad on that cycle. A start bit left queued moves a netted pad at a `Moved` halt, and the trace shows that edge one picosecond later. [avr.md](avr.md#sent-bytes) says when there is no fall at that time.
- On `USB_SERIAL_JTAG`, `t_ps` is the time the byte's packet went, and every byte of one packet has that time, as [esp32s3.md](esp32s3.md#what-it-models) says. On `UART0`, `UART1` and `UART2`, `t_ps` is the start bit, as that page says for a UART byte.
- `part` is the chip's part name and `usart` the USART's datasheet name. Neither needs quoting.
- `byte` is decimal, 0 to 255.
- Rows are in the order stop bits ended, then by part name, then by the USART's index in `usarts`, then in the order its chip sent them. Parse sorts parts by name, so that index order is the part order a parsed netlist has. On one USART that is also the order bytes started. With two USARTs at different bauds, `t_ps` can step back between rows of different USARTs.
- A frame still on the wire at `stop_ps` is not in the file. After an error the file keeps the bytes whose stop bit ended by `end_ps`, like the rest of `traces/`.
- A chip with a USART writes the file even when it sent nothing, as the header alone. So a reader can tell a circuit with no USART from a USART that sent nothing.

Python reads the bytes each USART sent like this. The comment is what it prints for the whole file of `packages/engine/tests/circuits/atmega-analog-serial`. On a file that is the header alone it prints `{}`, and with no file `open` raises `FileNotFoundError`.

```python
import csv, collections
text = collections.defaultdict(bytearray)
for r in csv.DictReader(open("run/traces/serial.csv")): text[r["part"], r["usart"]].append(int(r["byte"]))
print({key: bytes(data) for key, data in text.items()})  # {('u1', 'USART0'): b'512\r\n512\r\n512\r\n'}
```

A netlist with a `network` adds `network.jsonl`. A netlist without one does not, and the rest of its folder is the folder it had before. The file holds every row the network made at or before the last accepted step, one JSON object per line, in the order it made them. `index.json` has no key for it. A netlist with a `network` writes the file even when the network did nothing, so a reader can tell a circuit with no network from a network that was quiet. After an error the file keeps the rows made by `end_ps`.

Each line is the row's JSON. `t_ps` is the picoseconds from t = 0 at which it happened. `event` is `ap_up`, `ap_down`, `auth`, `assoc`, `deauth`, `disassoc`, `handshake`, `addba_declined`, `doze`, `wake`, `lost`, `dropped`, `dhcp_ack`, `dhcp_nak`, `static_ip`, `dns`, `nxdomain`, `unreachable`, `sntp`, `mqtt_conn`, `mqtt_sub`, `mqtt_unsub`, `mqtt_pub`, `mqtt_ping`, `mqtt_disconn`, `http` or `tls_alert`, then that event's fields. `part`, when the row names a station, is the part name of the chip whose radio held that station when the row was made. That is the chip whose authentication or association the access point last accepted on the station's MAC, whatever MAC the chip's eFuses hold. The access point holds one station per MAC, so when two chips join on one MAC, the later join takes it over and its rows name the later chip. A row with no station, such as `ap_up` or a publish the broker itself made, has no `part`, and neither does a row about a MAC no chip joined on.

```text
{"t_ps":0,"event":"ap_up"}
{"t_ps":1840000000000,"event":"http","sta":"02:00:00:00:00:01","scheme":"http","method":"GET","host":"plain.orbe.test","path":"/config","status":200,"body":"","part":"u1"}
```

A netlist with a chip that has a TWI adds `i2c.csv`. An ATmega328P has one. The file holds every phase the TWI master saw on the bus, one row per phase, as ASCII with `\n` line ends. `index.json` has no key for it, because its header names its columns. `packages/engine/tests/circuits/atmega-i2c-scan` probes addresses 1 to 126 with nothing on the bus, and its file starts:

```text
t_ps,part,phase,address,read,byte,ack
218062500,u1,start,,,,
232375000,u1,address,1,0,,0
322000000,u1,stop,,,,
349375000,u1,start,,,,
363687500,u1,address,2,0,,0
453312500,u1,stop,,,,
```

- `phase` is `start`, `repeated_start`, `address`, `data`, `stop`, `arbitration_lost` or `bus_error`.
- `t_ps` is the phase's first bus change, the first SCL or SDA edge the TWI read after the cycle the phase before it ended, while it owned the bus or had a phase under way. It is the first picosecond at or after that oscillator cycle. A START and a repeated START end at their SCL fall, an address or data byte at its ninth SCL fall, a STOP when SDA reads high, an arbitration loss at the SCL rise that read it, and a bus error at the SDA edge.
- `part` is the chip's part name.
- On an address row `address` is the 7-bit address, and on a data row `byte` is the byte, both decimal. `read` is 1 for a read and 0 for a write, and `ack` is 1 for an acknowledge and 0 for none, on both. On a write the target acknowledges, and on a read the master does. Every other cell is empty.
- Rows of one delivery are in the order phases ended, then in part order. A phase that ends on an input can end within one CPU cycle before a delivery already made, and that row is then written after a row that ended later.
- A phase still on the bus at `stop_ps` is not in the file. After an error the file keeps the phases that ended by `end_ps`.
- A chip with a TWI writes the file even when the TWI never ran, as the header alone.

`packages/engine/scripts/i2c_decode.py` decodes the bus from `logic.vcd` apart from the engine and checks it against this file, as [reference.md](reference.md#i2c) says.

A netlist with a chip that can send records of its own adds `link.csv`. An SPI replay, a pulse replay, an ESP32, an ESP32-S3 and an ATmega328P whose SPI or I2C bus runs as records can. So can a `ws2812` whose `DOUT` goes only to the next one's `DIN`, whichever chip drives the first, and its rows have `DOUT` as the pin. The file holds every record a chip sent, one row per record, as ASCII with `\n` line ends. `index.json` has no key for it, because its header names its columns. `packages/engine/tests/circuits/spi-replay` replays a display panel's start-up, and its file is:

```text
t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes
10800000,10000000,rp1,CS,spi,released,8/1:02 24/1:001100,0,e3b0c44298fc1c14,1
21000000,20000000,rp1,CS,spi,released,8/1:02 24/1:003a00,1,a25513c7e0f6eaa8,1
31600000,30000000,rp1,CS,spi,released,8/1:02 24/1:002a00,4,b40711a88c703975,1
41600000,40000000,rp1,CS,spi,released,8/1:02 24/1:002b00,4,df3f619804a92fdb,1
50900000,50000000,rp1,CS,spi,held,8/1:32 24/1:002c00,2,240fbad97784f181,4
52100000,52000000,rp1,CS,spi,released,,2,98cebd64dc25ea9c,4
60800000,60000000,rp1,CS,spi,released,8/1:02 24/1:002900,0,e3b0c44298fc1c14,1
```

- `t_ps` is the record's end and `start_ps` is its start, both in integer picoseconds. An ESP32's or ESP32-S3's `spi` record starts with its first clock, after any time its host holds for `CS`. `part` is the sender's part name. `pin` names the link on the sender. It is `CS` for a replay's `spi` record. For an ESP32-S3 `spi` row it is the pin its SPI2 chip select is routed to, such as `GPIO12`, or `SPI2` when CS is routed to none of the part's pins. For an ESP32 `spi` row it is the port, `SPI2` or `SPI3`. For an ATmega328P `spi` row it is the port pin of the chip select that was low at the record's end, such as `PB2`, or the clock's pin, `PB5` for its SPI hardware, with none. A bus its firmware shifts bits out on by toggling two port pins writes `spi` rows too, whose clock is the pin the firmware toggles. For an RMT `pulses` row it is the pad that carried the channel when the transmission started, such as `GPIO0`.
- `kind` is `spi`, `pulses`, `duty` or `i2c`. At this version an `spi_replay`, an `esp32`, an `esp32s3` and an `atmega328p` write `spi` rows, a `pulses_replay` and the RMT of an `esp32` or an `esp32s3` write `pulses` rows, an `esp32s3` writes `duty` rows from its LEDC, and an `atmega328p`'s TWI and the I2C0 and I2C1 of an `esp32` or an `esp32s3` write `i2c` rows. An `i2c` row's `pin` is the sender's `SCL` pin, such as `PC5` or `GPIO9`, or the port, `I2C0` or `I2C1`, when it is routed to none of the part's pins. While a bus's pull-ups have no supply an `esp32s3` moves the pins, and those transfers write no row.
- On a `spi` row, `cs` is `held` or `released`, the chip select at the record's end. `phases` lists each phase, space-separated, as `<bits>/<lanes>:<value>`, with the value in lowercase hex, one digit for each four bits or part of four. Such a bit-banged row whose bits are not whole bytes carries the bits before its first whole byte as its one phase, such as `3/1:5` for `101`. `bytes` is the data's length, `hash` is the first 8 bytes of the data's SHA-256, in lowercase hex, and `lanes` is how many lanes the data went on, 1, 2 or 4.
- On a `pulses` row, `phases` is `idle=0` or `idle=1`. The payload is each pulse as one level byte and its time as a little-endian `u64` of picoseconds, and `bytes` and `hash` are its length and hash.
- On an `i2c` row, `phases` lists the bus events, space-separated, as `S` a START, `W` and two lowercase hex digits a written byte, `R` the start of a read byte, `A` or `N` the master's ACK or NACK, `P` a STOP, and `pins` an `SCL` fall from which the master moves its pins, since the bus lost its supply inside a transfer. The row ends where a target acts on its last event. The targets' answer to that event follows it, `+` for an ACK or `-` for a NACK after a written byte, such as `W78+`, and the byte they put on `SDA` in two lowercase hex digits after `R`, such as `R5a`. `lanes` is the sender's `SDA` pin, such as `PC4` or `GPIO8`.
- On a `duty` row, `phases` is `<duty>/<2^resolution>@<hz>`, or `released` when the pin stopped carrying the PWM, and `bytes`, `hash` and `lanes` are empty.
- Every other cell is empty.
- Rows are in the order records ended, then by sender part name, then in the order each sender sent them.
- A record that ends after `stop_ps` is not in the file. After an error the file keeps the records that ended by `end_ps`.
- A chip that can send records writes the file even when it sent none, as the header alone.

A record is not a level, so no column of `analog.f64` and no signal of `logic.vcd` shows it. The replay's pins hold their idle levels in the trace for the whole run, and an ESP32-S3's SPI2 pads hold theirs while they are routed. An ESP32-S3's RMT pad holds `IDLE_OUT_LV` while it carries the channel, and the levels are in the `pulses` row.

A netlist with a display part adds `display.csv`. The file holds every pixel write a display part closed, one row per write, as ASCII with `\n` line ends. `index.json` has no key for it. `packages/engine/tests/circuits/st77916-replay` closes seven writes, and its file is:

```text
t_ps,part,x0,y0,x1,y1,bytes,hash
217900000,lcd1,20,24,99,68,7200,ee5398912b7c7604
305900000,lcd1,200,40,239,79,3200,035803db8411b1ee
418800000,lcd1,60,150,123,181,4096,1b59da792997e1c8
568300000,lcd1,300,200,329,289,5400,8bb51a3a998d6750
576650000,lcd1,0,0,1,2,14,5e6168bb2c6231b4
584850000,lcd1,350,350,353,351,8,df7c398fe7d1b2b3
587450000,lcd1,350,350,353,351,8,83c2e68d92ed8469
```

- `t_ps` is the time the write closed, the end of the record that closed it, in integer picoseconds. `part` is the display part's name.
- `x0`, `y0`, `x1` and `y1` name the window, first and last column and row, both ends included, before the memory access order maps them. An `ssd1306` row is a run of data bytes, and its window is the pixel rows of its pages: page `p` is rows `8p` to `8p + 7`. In page mode the window is the page from the run's first column to column 127. An `sh1106` row is the same in its own columns: the page from the run's first column to column 131, its last, in column addresses and not glass columns. A `RAMWR` begins at that window's top-left. A `RAMWRC` row names the same window, not the column and row where the continuation started. A write that wraps past the window's end still names that window.
- `bytes` is how many bytes the write took, and `hash` is the first 8 bytes of their SHA-256, in lowercase hex.
- Rows are in the order writes closed, then by part name, then in the order each part closed them.
- A write still open at `stop_ps`, a write that took no bytes, and a write a reset dropped are not in the file. After an error the file keeps the writes that closed by `end_ps`.
- A display part writes the file even when it closed no write, as the header alone.

Each display part also adds `display-<part>.<format>`, its frame memory at `end_ps`, named by the `format` in its `displays` entry, and `display-<part>.png`, what its glass shows at `end_ps`. The PNG is 8 bits a channel, red, green, blue and alpha, unfiltered, in stored deflate blocks, so its bytes depend on the pixels alone. [What the glass shows](#what-the-glass-shows) gives its pixels.

An `ssd1306` file, `display-<part>.mono-pages`, is its GDDRAM, 1024 bytes: page 0 to page 7, each 128 bytes, byte `c` of a page the segment `c` drives, and bit 0 of a byte the page's top row. A byte no write reached is zero. Segment remap is in the bytes, as [netlist.md](netlist.md#ssd1306) says. An `sh1106` file, also `display-<part>.mono-pages`, is its display RAM, 1056 bytes: page 0 to page 7, each 132 bytes, byte `c` of a page the segment `c` drives, in the same bit order. A reader takes the page length from `kind`, 128 for an `ssd1306` and 132 for an `sh1106`.

An `st77916` file, `display-<part>.rgb565`, is 259200 bytes, 360 rows of 360 pixels, rows top to bottom and each row left to right. The file keeps each pixel's bytes in the order they arrived. Firmware that sends the high byte first, as `packages/engine/tests/circuits/st77916-replay` does and as `COLMOD` 0x55 on this panel expects, gives big-endian RGB565. A reader must not assume little-endian. A pixel no write reached is two zero bytes. [netlist.md](netlist.md#st77916) says how a write maps its pixels, and [What the glass shows](#what-the-glass-shows) how a reader turns the file into the pixels a person sees.

A `co5300` file, `display-<part>.rgb888`, is its whole frame memory, 691200 bytes, 480 rows of 480 pixels, each pixel red, green and blue, a byte each. [netlist.md](netlist.md#co5300) says how a narrower pixel widens.

An `st7789` or `ili9341` file, `display-<part>.rgb565`, is its whole frame memory, 153600 bytes, 320 rows of 240 pixels, rows top to bottom and each row left to right, whatever window its glass shows. A `gc9a01` file is 115200 bytes, 240 rows of 240. Each keeps a pixel's bytes in the order they arrived, as an `st77916` file does. [netlist.md](netlist.md#st7789) says how a write maps its pixels, and [ILI9341](netlist.md#ili9341) and [GC9A01](netlist.md#gc9a01) where the step differs.

`packages/engine/scripts/render_st77916.py` plays a replay list into a panel apart from the engine and checks a run's `display.csv`, without `t_ps`, its frame memory file, and the `displays` entry's `registers`, `flags`, `madctl` and `colmod` against it, as [reference.md](reference.md#st77916) says.

`packages/engine/scripts/render_tft.py` plays an `st7789` example's replay and sources into a controller apart from the engine and checks a run's `display.csv` with `t_ps`, its frame memory file, its glass PNG, the `displays` entry and the warnings, as [reference.md](reference.md#st7789) says.

Each `sd_card` adds `card-<part>.blocks`, the blocks the run changed, in order. Each is 516 bytes: the block's number, 4 bytes little-endian, then its 512 bytes. A block the card was still busy with at `end_ps` is not in it.

A netlist with a `ws2812` adds `leds.csv`. The file holds every latch, one row per latch, as ASCII with `\n` line ends. `index.json` has no key for it. A latch is the chain after a low longer than the reset. `packages/engine/tests/circuits/ws2812-replay` latches once, and its file is:

```text
t_ps,part,count,grb
1669062501,ring,13,0010200111210212220313230414240515250616260717270818280919290a1a2a0b1b2b0c1c2c
```

- `t_ps` is the reset, in integer picoseconds. That instant can fall inside a pulse, before the record that carried the bits ends. `part` is the chain's name. `count` is its LED count.
- `grb` is green, red, then blue for LED 0 onward, six lowercase hex digits each, with no separators.
- Rows are in order of time, then by part name.
- A frame still open at `stop_ps` is not a row. After an error the file keeps the latches at or before `end_ps`.
- A `ws2812` writes the file even when it never latched, as the header alone.

`packages/engine/scripts/ws2812_decode.py` reads `DIN` in `traces/logic.vcd` apart from the engine and checks the rows and the `leds` entry, as [reference.md](reference.md#skips) says. A `pulses_replay` holds its pin at the idle level, so the bits of `packages/engine/tests/circuits/ws2812-replay` are in the record and not in that VCD.

`end_ps` is the last row's time, and the same number as `observations.end_ps`. It is less than `stop_ps` only when the run reported an error. The grid rows before the error stay, and the last accepted step is the last row. A run that fails at t = 0 writes no `traces/`.

A transient whose grid gives more than `min(1000000, 67108864 / columns)` rows is refused before it solves, with one `trace.too_large`. 67108864 is 2^26 f64 values, 512 MiB. `columns` is the width of `analog.f64`. The cap counts `analog.f64` and not the envelope, which stores at most twice as many values. Writing the folder keeps a second copy of the trace bytes. A run at this cap peaks near 1.02 GiB without the envelope and near 3.02 GiB with it. The refused run writes `{}` to `observations.json` and no `traces/`. The row count depends only on `stop_ps` and `grid_ps`, so a run that is not refused never runs out of rows. Edges, jumps and chip events cost steps, not rows. Those steps can end the run at [`solver.step_limit`](diagnostics.md#solverstep_limit). `packages/engine/tests/circuits/rc-switch` writes 4051 rows, `packages/engine/tests/circuits/button-led` 2001, `packages/engine/tests/circuits/v-pulse-rc` 1401, `packages/engine/tests/circuits/current-pulse` 801, `packages/engine/tests/circuits/ne555-led` 401, `packages/engine/tests/circuits/atmega-blink` 401, `packages/engine/tests/circuits/atmega-board-blink` 401, `packages/engine/tests/circuits/atmega-board-button` 21, `packages/engine/tests/circuits/atmega-board-knob` 111, `packages/engine/tests/circuits/atmega-button` 101, `packages/engine/tests/circuits/atmega-analog-serial` 951, `packages/engine/tests/circuits/atmega-fade` 15701, `packages/engine/tests/circuits/atmega-serial-echo` 121, `packages/engine/tests/circuits/atmega-i2c-scan` 201, `packages/engine/tests/circuits/npn-sweep` 521, `packages/engine/tests/circuits/pnp-sweep` 521, `packages/engine/tests/circuits/nmos-sweep` 521, `packages/engine/tests/circuits/npn-pulse` 1101, `packages/engine/tests/circuits/st77916-replay` 41, `packages/engine/tests/circuits/atmega-ws2812` 21, `packages/engine/tests/circuits/ws2812-replay` 5, and `packages/engine/tests/circuits/npn-blinker` 2001.

Python with numpy reads one column like this:

```python
import json, numpy as np
ix = json.load(open("runs/rc/traces/index.json"))
t_ps = np.fromfile("runs/rc/traces/time.u64", "<u8")
refs = [c["ref"] for c in ix["analog"]["columns"]]
vout = np.fromfile("runs/rc/traces/analog.f64", "<f8").reshape(len(refs), ix["rows"])[refs.index("#net.vout")]
env = np.fromfile("runs/rc/traces/envelope.f64", "<f8").reshape(len(refs), 2, ix["rows"] - 1)
lo, hi = env[refs.index("#net.vout")]  # interval k spans t_ps[k] to t_ps[k + 1]
```

## What the glass shows

The frame memory file is what the panel holds, not what a person sees. The engine draws what the glass shows, and a viewer only paints those pixels. `Display::pixels` on a session gives them, as [engine.md](engine.md#sessions) says.

For an `st77916` the pixels are 360 rows of 360, rows top to bottom and each row left to right, each pixel red, green, blue and alpha, one byte each:

- A pixel whose centre lies outside the round glass is transparent, `[0, 0, 0, 0]`. [netlist.md](netlist.md#st77916) defines the circle. 101780 of the 129600 pixels are on the glass.
- When `display_on` is false, `sleep` is true, or `reset` is true, every pixel on the glass is opaque black, `[0, 0, 0, 255]`.
- Otherwise a pixel is its two frame memory bytes read as big-endian RGB565, high byte first. The frame memory holds only pixels written while `COLMOD`'s low three bits are 5, 16 bits a pixel, as 0x55 is. The panel drops a write in any other format, so `colmod` at the end does not change how a pixel reads. Each channel widens to 8 bits by bit replication: the channel's top bits repeat below it, so 5 bits `v` become `v << 3 | v >> 2` and 6 bits become `v << 2 | v >> 4`. Replication keeps 0 at 0 and takes full scale to 255, lands every value within one of `v * 255 / full scale`, and needs no table or division.
- When `inverted` is true the pixel is shown as written. When it is false each channel is inverted, `255 - c`. That is this panel's sense of `INVON`, a board observation [netlist.md](netlist.md#st77916) records.
- Alpha is 255 on the glass.

The glass does not dim. `brightness` stays a separate number in the `displays` entry, and a viewer applies it.

`packages/engine/tests/circuits/st77916-replay` ends with `inverted` false, so its unwritten pixels, all zero bytes, show white on the glass.

For a `co5300` the pixels are the glass, `height` rows of `width`, from frame memory column `glass_x` and row `glass_y`, on a round glass as an `st77916`'s. Each shows its three bytes as they are, with red and blue swapped while `madctl` bit 0x08 is set, and each channel inverted while `inverted` is true. `dbv` dims nothing there. A viewer applies it.

For an `st7789`, an `ili9341` or a `gc9a01` the pixels are the glass, `height` rows of `width`, rows top to bottom and each row left to right, each pixel red, green, blue and alpha, one byte each. Glass pixel `(x, y)` is frame memory column `glass_x + x` and row `glass_y + y`, or column `glass_x + width - 1 - x` when `glass_flip_x` is 1 and row `glass_y + height - 1 - y` when `glass_flip_y` is 1. A `gc9a01` pixel whose centre lies outside the circle of diameter `width` about the glass centre has alpha 0. The others are opaque.

- When `display_on` is false, `sleep` is true, or `reset` is true, every pixel is opaque black, `[0, 0, 0, 255]`.
- Otherwise a pixel is its two frame memory bytes read as big-endian RGB565, each channel widened by bit replication as for an `st77916`.
- The colour order bit swaps red and blue: `madctl` bit 0x08, flipped when `lcmctrl` bit 0x20 differs from its reset value 0x2C. `inverted`, flipped when `lcmctrl` bit 0x10 differs from it and again when `glass_inverted` is 1, inverts each channel, `255 - c`, as the sheet has `INVON`.
- Alpha is 255.

The glass does not dim, and a viewer applies `brightness`. The model reads `INVON` as the sheet does. A module whose glass inverts on its own, so that its start-up sends `INVON` for true colours, as Adafruit's and TFT_eSPI's start-ups do, shows each channel inverted here unless its part builds its glass inverted, as `lcd-st7789-240x240` does.

For an `ssd1306` the pixels are 64 rows of 128, each opaque white when lit and opaque black when dark. The panel is wired for the settings the module's makers, Adafruit SSD1306 and U8g2 send, segment remap `A1h`, COM scan `C8h` and COM pins `DAh 12h`, which put column address 0 at the left and page 0 at the top, the header's side:

- When `display_on` is false, `reset` is true, or the charge pump is off, bit 2 of `charge_pump` clear, every pixel is dark. The module has no other supply for the panel's drive voltage.
- Glass column `x` shows segment `127 - x`, byte `127 - x` of each page.
- Glass row `y` is the COM line row `y` of the scan reaches with `com_scan` 1, and row `63 - y` with `com_scan` 0, so a normal scan shows the picture upside down. With bit 4 of `com_pins` clear, sequential COM, scan row `r` is `2r` in the top half and `2r - 63` in the bottom half. Bit 5, left and right remap, adds 32 modulo 64. Adding `offset` modulo 64 gives the row counter. A counter past `multiplex` is dark. Otherwise the GDDRAM row is the counter plus `start_line`, modulo 64.
- A pixel is lit when its GDDRAM bit is set, or for every pixel when `entire_on` is 1, and `inverted` flips that.

For an `sh1106` the pixels are the same 64 rows of 128 and the rules are the same, with two changes. The glass sits on segments 2 to 129 of its 132, so glass column `x` shows segment `129 - x`, byte `129 - x` of each page, and with `A1h` that is column address `x + 2`. Columns 0, 1, 130 and 131 stay in the RAM and off the glass. The DC-DC converter takes the charge pump's place: with bit 0 of `dc_dc` clear every pixel is dark, since the module has no outside `VPP`, which SH1106 V2.3 Table 8 asks for with the converter off and the display on.

Contrast dims nothing on the glass. `contrast` stays a setting, and a viewer may apply it. The panel's colour is not drawn.

For an `hd44780_i2c` or an `hd44780` the pixels are 68 rows of 320, drawing a blue negative transmissive 16x2 character glass. Its frame memory file `display-<part>.hd44780` is 144 bytes: 80 bytes of DDRAM (row 0 at `0x00..0x27`, row 1 at `0x40..0x67` stored at bytes `40..79`) followed by 64 bytes of CGRAM (8 custom 5x8 characters). Settings are `backlight`, `cursor`, `blink`, `two_line`, `shift`, `ac`, `in_cgram` and `powered`, and an `hd44780` adds `contrast`, 1 while `VDD - V0` is at least its `lcd_voltage`. `blink` is 0 with blink off, 1 while the blinking character at the cursor shows all its dots, and 2 otherwise. A glass with `contrast` 0 draws no characters. When `backlight` is on, the glass is blue backlit, and while `powered` each visible character in `display_on` mode is drawn in white using the Hitachi A00 ROM 5x8 font (with `0x00..0x07` and `0x08..0x0F` read from CGRAM), plus the underline cursor, and the cell at the cursor drawn all dots while `blink` is 1. An `hd44780_i2c`'s `backlight` is on only while `powered`, and an `hd44780`'s follows its backlight LED whatever `VDD`. When `backlight` is off, the glass is dark. The screen reading's art marks a pixel of these glasses lit only when all of red, green and blue are at least half scale, so the white dots read `#` and the blue glass between them `.`.

## Determinism

One binary on one platform writes the same bytes for the same input bytes and the same `created_at`.

Reordering `parts` and `nets` in the JSON keeps `observations.json` and `diagnostics.json` identical. The copied `netlist.json` still follows the input, so that file changes when the input bytes change.

Two CLI runs of one file differ only in `created_at`. That includes every byte of `traces/`, `logic.vcd` too. Trace values are the solver's f64 bits, written without a float printer.

## Replacing a directory

`orbe-run run` creates `<dir>`. It replaces an empty directory. It replaces a previous run, from any version of the engine. A previous run is a non-empty directory whose `manifest.json` is an object with three keys of this shape. `run_format` is an unsigned integer, of any value. `input` is an object whose `file` is `netlist.json`. `created_at` is `YYYY-MM-DDTHH:MM:SSZ`. Every other key is ignored.

It leaves a non-directory path alone and returns `io_error`. It leaves any other non-empty directory alone and returns `io_error`. A `manifest.json` that only has `{"app":"web"}` is not a previous run.

A crash can leave `<dir>.partial.<digits>` or `<dir>.replacing.<digits>` next to the destination. When `<dir>` is missing, the write moves the newest `<dir>.replacing.<digits>` directory, or symlink to a directory, back to `<dir>` before it checks whether `<dir>` may be replaced. A write that leaves `<dir>` in place also leaves those siblings in place. A write that replaces `<dir>` removes each sibling. A directory is removed as a directory. A file or a symlink is removed as a file. Removal never follows a symlink, so the directory it points to keeps its contents. The rename of the new folder onto `<dir>` commits the run. A failure while deleting the backup after that rename does not fail the run.

Whether a directory is a previous run depends on its manifest alone, so a transient run replaces an operating point run and the other way round. A replaced run's `traces/` goes with it.

`<dir>.partial.<digits>` and `<dir>.replacing.<digits>` belong to the engine. The engine may remove them. Concurrent `orbe-run run` processes that share one `--out` are unsupported.

## Run format

`run_format` versions the whole folder. A reader that knows one `run_format` can read every folder written with it.

- A reader ignores a key it does not know, in every JSON object, and a file it does not know.
- A CSV file whose header names its columns may gain columns at its end. A reader picks the columns it reads by their header names and ignores a column it does not know.
- A new key, a new file, a new diagnostic code and a new severity keep `run_format`. `traces/envelope.f64` and the `envelope` key in `traces/index.json` are such additions, and the index `format` stays 0.
- Removing or renaming a key, or changing a type, a unit, a meaning or a binary layout, bumps it.

`traces/index.json` keeps its own `format`. A change that bumps it also bumps `run_format`, so `run_format` alone answers whether a reader can read the folder.

`orbe-run run` replaces a previous run of any `run_format`. [Replacing a directory](#replacing-a-directory) says how it recognises one.

## Comparing two runs

`packages/engine/scripts/compare_runs.py <base> <branch>` compares two run folders and reports what changed. When either folder holds a run's files, both must. Given two folders that are not runs, it pairs each run folder under the first with the one at the same path under the second, and a run only one tree holds is a change. Of each run folder it reads `manifest.json`, `diagnostics.json`, `observations.json` and every file under `traces/`, and no other file. It compares a file only when both folders hold it, and it sorts what it finds three ways.

The tool follows links. A link inside a run folder must lead to a file or folder inside that run folder. A link in a tree, above the run folders, may lead anywhere. A link that leads nowhere, or that leads back to a folder holding it, is an error.

A **verdict** is what the run decides. A verdict that differs is a change, and the tool exits 1.

- In `diagnostics.json`, each diagnostic's `code`, `severity` and `refs`, its kind, part and pin, and each `data` value that is not a decimal or a `_ps` time. Diagnostics pair in order within each kind, part and pin, so one that only one run raised is a change.
- In `traces/logic.vcd`, each signal's level at t = 0 and its levels after that, in order, and the order of the edges across signals. Two edges that swap places, even at one time or by less than `--time-ps` allows, are a change.
- In each CSV of `traces/`, the rows in order with every column but the times. Rows are compared within each sender, its `part`, `usart` and `pin` where the file has them, because two senders' rows can swap places in the file when a time moves.
- In `traces/network.jsonl`, the rows in order with every field but the `_ps` times.
- A time one run gives and the other leaves empty or null, such as a diagnostic's `t_ps`.
- Every other file in `traces/`, such as a frame memory file or a glass PNG, byte for byte. That is each file but the CSVs, `logic.vcd`, `network.jsonl`, `index.json` and the files `index.json` names.
- In `observations.json`, `end_ps`, each switch's edge states in order, `displays`, `leds`, and `logic` when the folders have no `logic.vcd`.
- A file, a CSV column, an `analog.f64` column, an `op` ref or a signal one engine folder holds and the other lacks.

A **time** is when something happened. That is a signal's edge, a switch's edge, a row's `t_ps` and any other `_ps` column or field, and a diagnostic's `t_ps`. The report gives the most each one moved. A time that moves counts as a change, unless `--time-ps <ps>` allows that much.

A **reading** is a number the run measures. That is each column of `analog.f64`, at every row and at its envelope's minimum and maximum between rows, `op` when the run has no trace, and each decimal or `_ps` value in a diagnostic's `data`. The report lists the readings that moved, worst first, with how far, where, and that as a share of the column's span over the base run. A column whose span is under a millionth of the widest span in its unit, such as the femtovolts an ideal rail wanders, takes that millionth as its span, as the engine's own model tests do. A `data` value's share is of its own size. A reading fails the comparison only when `--bar <share>` is given and it moves by more.

A **near flip** is a reading that turns near or stops being near, by each `near` entry's `code`, `limit` and `ref` in `observations.json`. The report lists every flip on a `near` line. A flip is no verdict change, since a near reading is bench advice and the run stays clean. A run folder written before `near` reads as having none.

A run can carry a bus as records where the other run solves its edges, as an I2C bus that runs as records does. When one run's `link.csv` holds a sender's `i2c` rows and the other run's has none for that sender, the tool decodes the other run's `logic.vcd` edges on the row's `pin` and `lanes` pins, SCL and SDA, into the rows a master's records give, the targets' answers included, each ACK or NACK as SDA reads at a written byte's ninth `SCL` rise and each byte the master reads. It compares those with the records op for op, as verdicts, and their `t_ps` as times. An ESP32-S3's record ends on its 480 MHz tick, and a pad change on its edges lands 1 ps after, so a compare of an S3 run's records against its edges passes `--time-ps 1`. It then takes the decoded transfers' edges, from each START to its STOP, out of every signal whose levels match SCL's or SDA's, so the pins on the bus compare as idle lines. A records line's analog readings still move, since its level is not a held reading.

An ATmega328P's `spi` rows pair the same way. The tool reads `MOSI` (`PB3`) at each `SCK` (`PB5`) rise of the other run's edges inside each record's window, from its `start_ps` to its `t_ps`, most significant bit first, and compares each window's phase, byte count and hash with the row's, as a verdict. The bits before the first whole byte are the window's phase. A bus the firmware toggles by hand has other pins, so when `SCK` and `MOSI` do not carry every row's bits, the tool tries each pair of the chip's pins whose first has a rise inside the first row's window, and keeps the first pair that carries them all. It takes those edges out of the clock and data pins and every pin with the same edges, and the edges of the `DIN` of each part whose `CLK` has the clock's edges out of both runs, up to 25 ns after each window, since a MAX7219 chain passes each bit on through its `DOUT`. A burst split by a halt, such as a store to another pin between two bits, leaves gaps its rows do not cover, from the latch pin's fall to the first row and from a row whose `cs` is `held` to the next row or the latch's rise. The tool takes the edges there out too, and a clock rise there, a bit no row holds, is a verdict. Rows both runs hold, such as the SPI master's on the chip select a sketch also bit-bangs, compare as rows, matched in order by what they carry, and only the rest pair with edges. A `link.csv` with no row holds no record, as a missing one does, so a run whose chip could send records and sent none compares with a run that has no file.

`manifest.json` and `netlist.json` are not compared. The report notes when the two runs read different netlists. Two runs of one netlist on one build report no change. `--limit <n>` sets how many times and readings each run lists, 5 by default, and `--warnings` lists each second run's warnings by kind, part and pin, with how many and when the first came.

```text
pack/hb-20k-fast: same verdicts, 1 time past 0 ps, 34 readings moved
  time     warning rating.current #d_ls.i starts moved by up to 9 ps
  reading  #d_ls.p moved 0.2235 W at the high between rows at 9.95 ms, 9.24% of its span 2.419 W
  reading  #l_load.i moved 0.2007 A at the row at 9.985 ms, 8.48% of its span 2.366 A
```

The tool exits with one of three codes.

- 0 when it read every file in full and every verdict is the same.
- 1 when a verdict changed, a run is in only one tree, or a time or a reading passed its option. Two trees whose runs pair with none exit 1 too.
- 2 when it cannot answer. It prints what was wrong on stderr. That is a folder that is missing or holds no run, two trees that hold no run at all, a `--bar` that is not a finite share of 0 or more, a link the tool cannot follow, an engine folder without `manifest.json`, `diagnostics.json` or `observations.json`, and a file that is empty, cut short, not UTF-8 or not the shape this page gives. A `manifest.json` that is not an object, a CSV row with more or fewer cells than its header, a time that is not a whole number of picoseconds, a value in `analog.f64` or `envelope.f64` that is not finite, a JSON number that is NaN, infinite or too large for a float, a trace with no rows, and a `logic.vcd` cut off in its header or inside `$dumpvars`, or with a `$scope` that has no name, are all of these.

[README.md](README.md#comparing-a-branch) says how to compare every Block and the hard-case pack between two commits.

### A folder from a capture

The tool reads a folder the engine did not write the same way, so a capture from a real board can fill one. A folder whose `manifest.json` has no `run_format`, or that has no `manifest.json`, compares only on what both folders hold. A file, a signal or a column the other folder lacks is noted, and is not a change. Such a folder needs no `netlist.json`.

The report adds a `compared` line naming each file it compared. A file counts only when the tool compared at least one value in it, so an `observations.json` that shares no key with the other folder's does not count. The two folders must share at least one file it can compare, and their samples and edges must overlap in time. Otherwise there is nothing to compare, and the tool exits 2.

- `logic.vcd` may use a timescale of 1, 10 or 100 `s`, `ms`, `us`, `ns` or `ps`, and holds single-bit signals, each named by its `$scope` and `$var` as a ref is. A signal's level at the start is the one `$dumpvars` or `#0` gives it. A file without either starts each signal unknown, and its first value is an edge at its own time. A capture's clock can put two edges at one time, so edges at one time have no order there.
- `index.json`, `time.u64` and `analog.f64` may hold only the probed columns, at sample times of their own. When the two folders' rows differ, the tool reads the second between its rows as straight lines at the first's rows, and compares no envelope. `envelope.f64` and its key may be absent.
- A CSV is read by its header's names, so a capture writes the columns it has, such as `t_ps,part,usart,byte` for the bytes a UART sent.
- `diagnostics.json` and `observations.json` may be absent.
