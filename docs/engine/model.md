# Device models

`orbe-model`, in `packages/model`, is the contract a device implements. It is unstable: any release may change a trait or a type, whatever the crate's version.

A built-in device is a folder in `packages/engine/src/device/<kind>/`. `model.rs` is the device, written against `orbe_model` and `std` alone. `mod.rs` holds the netlist struct, the JSON wire type, and the device's `Row`, which names the events it takes. A device kind is also a row in the `chip` group of `define_kinds!` in `packages/engine/src/netlist/catalog.rs`, which reads its JSON and gives `orbe check` its pins, and a `Chip` variant in `packages/engine/src/netlist.rs`. The compiler then names each `match` on `Chip` that needs an arm. One is `Model::device`, the device table, whose arm maps a part to its row. [add-a-kind.md](add-a-kind.md#a-chip-or-a-device) covers the row. `orbe-device-check` builds every `model.rs` in a crate whose only dependency is `orbe-model`, so a `model.rs` that names the engine, or any other crate, fails the workspace build. Every built-in device is on the contract. The CST816 and the CST9217 are I2C targets. The SG90 is a pulse target that shows a shaft angle. The quadrature encoder turns toward a live input and shows its shaft angle. The detent knob turns toward a live input and closes one contact a detent. The WS2812 is a pulse target. The DHT22 is a pulse target on an open-drain line that reads the world and answers with a train. The ST77916 is an SPI target with a PWM pin, and shows a screen. So is the ST7789, whose screen a table row sizes and whose part's params place its glass. The 74HC595 and the 74AHCT125 watch their logic pins and drive push-pull outputs. The SPI and pulse replays drive their pins while the engine sends their records.

## State

A device is its state. `State` is `Clone + Send + 'static`. A clone is a checkpoint: the engine keeps several copies of each part, runs one ahead, and keeps or drops it by copying. A move is not a checkpoint. A landing copies the state, so a device whose size depends on a param, such as an LED chain, takes its size as a const generic, and the engine builds the smallest that holds the part. The WS2812 comes in 16, 64, 256 and 1024 LEDs.

Building a run clones each device whole three times: once for the operating point, and once each for the committed copy and the copy ahead. After that the engine copies a state only with `State::copy_from`, and only onto a copy made before or after it: it runs the copy ahead of the committed one and copies one over the other. The default copies the whole state. A large memory that calls write in parts goes in `HeapPages`, pages of equal size on the heap. Each page keeps the generation of its last write, and `HeapPages::copy_from` copies only the pages whose generations differ, so a device whose `copy_from` copies its pages that way pays for the pages a run wrote, not the whole memory. Moving the device moves a pointer, so a memory too large to move on the wasm stack, which is 1 MiB, can live there. The ST77916's frame memory is 360 rows of 720 bytes in 45 pages of 8 rows, 259,200 bytes, the CO5300's 480 rows of 1440 bytes in 60 pages, 691,200 bytes, and the ST7789's is 320 rows of 480 bytes in 40 pages, 153,600 bytes. All are `HeapPages`, and a pixel write marks the page it lands in.

Equal generations mean equal pages only between a state and a copy made before or after it. Two copies that both wrote since they split can share a generation with different bytes, so the engine never copies one over the other.

## Device

| Method | What it does |
| --- | --- |
| `new(params)` | Builds the device from its part's logic params, at power-on. Electrical params stay in the engine. |
| `run_until(cx, limit)` | Runs from the last time it reached. Returns the first stop in `(reached, limit]` where its drives may change or it samples, or `None` once it has done everything up to `limit`. A run split at any limit is the same run. |
| `drive()` | One `Drive` per output it declares, in order: high, low, pull-up or off. |
| `draw()` | The `Draw` it takes from its supply while powered: `amps` while the supply is at or above `holds_above_v`, fading as `3 x^2 - 2 x^3` of it below, with `x` the supply over `holds_above_v`, to none at 0 V. `Draw::NONE` by default. |
| `released_draw()` | The `Draw` it takes while its supply gate is off, when `min_supply_v()` is `Some`. `Draw::NONE` by default. Once a start failed because the supply cannot carry `draw()`, as behind an open switch, the host stamps `draw()` in its place for the rest of the run. So `draw()` after `supply_released()` is what the device draws on powering up. |
| `supply_released()` | Resets state, drives and draw when the supply gate switches from powered to released, so re-powering stamps the post-reset image with no 1 ps lag. Does nothing by default. |
| `supply_powered(levels)` | Initializes state, drives and draw from the watch `levels` when the supply gate switches from released to powered (and again in later settle rounds of that same instant if those watch levels move), so power-up outputs that depend on an input level (such as `OE`) reflect the settled instant with no propagation delay. Does nothing by default. |
| `input(cx, at, levels)` | Its watches' levels from `at` on. |
| `sample(cx, at, volts)` | The volts of its samples at a stop that asked for them. A device with `TRACKS_SUPPLY` is also sampled at every accepted step. |
| `margin(volts)` | For a device with `TRACKS_SUPPLY` that holds a value read from its samples between landings: how far `volts`, its samples' volts on a solution, are from moving it. Above 0 while it holds, at or below 0 once a sample would take them. The run lands at the first picosecond of a step where it reaches 0, as at a watch's flip, and samples the device there. It reads the device as at its last landing. Infinite by default. |
| `event(cx, at, event)` | An event it declares, with fields the engine has checked against the declaration. |
| `shows()` | What this device shows, `SHOWS` by default. A device whose params size its screen returns that size, with the same variant and kind. The engine reads this and not the const. |
| `view()` | What it shows now, the `View` that `shows()` declares. `View::Nothing` by default. |
| `shifted()` | The bits its serial shift register took from its pins or from a record, how many it had taken when it was last cleared, and how many when it last latched, as `Shifted`. `None` by default. `net.undriven` reads it. |
| `glass_check()` | For a screen whose part gives the settings its glass needs: how many there are, each start that showed a picture with one missing or different, and whether a person sees such a picture now, as `GlassCheck`. `None` by default. [`chip.glass_settings`](diagnostics.md#chipglass_settings) and the page's mark on a screen read it. |
| `sampling()` | Which of its samples the stop it waits at reads, bit `k` for sample `k`, so [`net.undriven`](diagnostics.md#netundriven) can say a converter measured a pin nothing drove. 0 by default. |

`SHOWS` is what a device shows besides its drives, and `view()` returns the matching `View`.

- `Shows::Nothing`, the default.
- `Shows::Leds { kind, order }`, an LED chain. Its view is three bytes per LED in `order`.
- `Shows::Screen { kind, width, height, format }`, a screen. Its view is the frame memory, in `format`, and a `Panel`: whether the display is on, inverted, in reset or asleep, its controller's `Settings`, how many registers hold a write it stores and does not run, and the last duty its backlight pin took. `rgb565` is rows top to bottom, two bytes a pixel, as an ST77916 holds them, and `rgb888` three, as a CO5300 does. A controller whose glass shows a window of a larger frame memory, as an ST7789's does, gives its glass's size in `shows()` and its whole frame memory in the view, and its kind says how large that memory is. `mono-pages` is 8-row pages top to bottom, one byte a column of a page with bit 0 its top row, as an SSD1306 holds them, 128 bytes a page, and an SH1106, 132 bytes a page. `hd44780` is 80 bytes of DDRAM followed by 64 bytes of CGRAM, as an `hd44780` or `hd44780_i2c` holds them. `Settings` names each of a controller's own values that changes what the glass shows, such as an ST77916's MADCTL and COLMOD or an SSD1306's contrast and COM scan, at most 12, in an order the device fixes. A screen kind is one the engine draws, as [run-folder.md](run-folder.md#what-the-glass-shows) says.
- `Shows::Angle`, a shaft angle. Its view is `View::Degrees`, the angle in millidegrees, 0 to 180 000 on a servo and unbounded on an encoder. `angle_at(at)` gives the angle at a read between stops.

`INPUTS` names the live inputs a device reads with `cx.input(index)`, such as an encoder's `detents`. A session's `set` changes one, and the engine stops every run at the change, so `run_until` reads one value from the time the device reached to its limit.

The engine lists a part in `observations.json` `leds` only when its device declares an LED chain, and in `displays` only when it declares a screen.

`MIN_SUPPLY_V` is the supply a device powers up from, and `None`, the default, drives at any supply. A supply that rounds to it at 3 significant digits counts as at it, as [`rating.supply_low`](diagnostics.md#ratingsupply_low) reads its minimum, so a part that warning is quiet about has always powered up. The host drives the outputs and stamps `draw()` once `V(VCC) - V(GND)` rises to it, and turns them off and stamps `released_draw()` once it falls below `RELEASE_SUPPLY_V`, until it rises to `MIN_SUPPLY_V` again. `RELEASE_SUPPLY_V` defaults to `MIN_SUPPLY_V`, a band of none. A device whose thresholds come from its part params returns them from `min_supply_v()` and `release_supply_v()`, which the host reads once, at power-on. When the gate switches from powered to released, the host calls `supply_released()` and refreshes its cached drives and draw immediately, so any re-powering stamps the post-reset image. When the gate switches from released to powered, the host calls `supply_powered(levels)` with the watch levels on that solve and refreshes its cached drives and draw immediately; if a later settle round at that same instant moves the device's watch levels, the host calls `supply_powered(levels)` again with the updated levels and re-settles when drives or draw change. A device that acts on its supply itself watches it, with the same thresholds when it powers down with its gate.

Only `run_until`, `supply_released` and `supply_powered` change the drives. Any call may change the draw. The host stamps the draw it read at the last stop, `supply_released` or `supply_powered`, and a change from another call takes effect at a stop the host adds 1 ps after it. `input`, `sample`, `event`, and every call of a role, such as `write` or `pulse`, leave them alone. What they cause comes at least 1 ps later, at a stop. The engine checks this after each of those calls, in every build, and panics on a device that breaks it.

`cx` is what a device may do during a call besides change its own state. The engine reads it after every call. `broke(rule, at)` names a rule and the time. The first time a device breaks each rule in a run is a `chip.protocol` warning, and the rule is the warning's `rule`, such as `bit`. `unmodeled(feature, at)` names something the part has and the device does not run, which is a `chip.unmodeled_feature` warning, an orbe limit and no mistake in the build. `supply_low(work, at)` names work the part did under its minimum supply, a `chip.supply_low` warning. One call keeps the first rule and the first work it names, and every feature, since one register write can turn on several. A name the engine does not know panics. `show()` says what an LED chain shows changed. The engine copies the view after that call, at the call's time, as a latch row. `drew(drawn)` is a pixel write a screen closed: its window, the bytes it took, and the first 8 bytes of their SHA-256, which `orbe_model::Sha256` makes. A call closes at most one. The engine writes it as a `display.csv` row at the call's time. A device that is not an LED chain and calls `show`, or is not a screen and calls `drew`, panics. A row from `run_until` takes the time of the stop it returns. `passes()` says the device's output runs as records in this call, as [engine.md](engine.md#pulse-targets) says. Such a call hands its output's edge on with `pass(at, level)` and drives no pin. `at` may be in the past, since a record lands at its end. A call passes at most one edge, and a call that does not pass and hands one on panics. `world(quantity)` and `pulses(start, train)` are in [The world](#the-world) and [Pulse targets](#pulse-targets).

## The world

`WORLD` lists the world quantities a device reads, `temperature`, `humidity`, `light` or `pressure`. It is empty by default. The device declares them in its code, so the host fills exactly the quantities the code reads, and a part file cannot drift from them. A netlist with a part whose device reads a quantity must declare that quantity in its `world`, or the part is `netlist.world` with rule `undeclared` on field `kind`. A scene adds each quantity its devices read to the ones it must declare.

`cx.world(quantity)` is that quantity's value at the call's time: the value after every change strictly before that time, the rule the trace and `World::before` use. A call at a change's own time reads the value before it. For `run_until` the time is `limit`. The engine lands every core whose device reads a quantity at each change of that quantity, so a run from a commit never crosses a change and reads one value for its whole span. A quantity the device did not declare in `WORLD` panics. A device that reads nothing gets an empty `Cx`, and its calls cost what they cost before the world existed.

## Live inputs

`INPUTS` names the live inputs a device reads, such as the HC-SR501's `motion`, at most 8. It is empty by default. Each is a field of the part's netlist entry, a value or a `steps` waveform in the unit its row gives, and a session moves it as it moves a potentiometer's `position`. A bool input holds 0 or 1.

`cx.input(index)` is that input's value at the call's time, by the rule `cx.world` uses: the value after every change strictly before it. The engine lands the device at every change of any of its inputs, so a run never crosses one and reads one value for its whole span. The earliest a device acts on a change is 1 ps after it, at a stop, since a stop comes after the time the device reached. An index the device did not declare panics.

## I2C targets

An `I2cTarget` is a device on an I2C bus. The engine runs the bus: it watches `SCL` and `SDA`, matches the address, drives `SDA` for each ACK and read bit, and holds `SDA`'s timing. The device sees transfers and bytes.

| Method | What it does |
| --- | --- |
| `awake()` | Whether it answers its address. A target that does not leaves the address unacknowledged, and the host calls nothing else for that transfer. Awake, unless the device says otherwise. |
| `start(cx, at, dir)` | The master addressed it, to read or to write. |
| `write(cx, at, byte)` | A byte the master wrote. It returns whether to ACK. |
| `read(cx, at)` | The next byte the master reads. |
| `master_ack(cx, at, more)` | The master's ACK or NACK after a read byte. |
| `stop(cx, at)` | A STOP. |
| `talked_beside(cx, at)` | The master called the address the host was told belongs to a part beside this one that no model runs. Nothing answers it. Does nothing, unless the device says otherwise. |

[engine.md](engine.md#i2c-targets) gives the order of the calls on the bus.

## Pulse targets

A `PulseTarget` is a device on a pulsed line. The engine watches the line, times each level, and calls the device when a level ends. The device sees the level and how long it held. `IDLE` declares the level the line rests at and how many picoseconds a rest lasts before the line is idle.

`OPEN_DRAIN` declares that the device can pull its line low. Its part has one output, the drain, and the line rises on the circuit's pull-up. Such a device answers with a train: `cx.pulses(start, train)` queues `train` from `start`, later than the call. Each level of a `Pulses` with `idle` high is a span: a low pulls the line low through the drain for its picoseconds, and a high releases it. After the last level the line is released. The host's pulse engine plays the train: it stops the core at each edge, at its picosecond, and the analog solve gives the line's fall and its rise through the pull-up. The engine still watches the line and calls `pulse` for each level it sees, the device's own levels included, timed between the watch's crossings. The train is part of the core's state, so a copy rewound into it plays the rest from where its commit stood. A device queues at most one train at a time. A call that queues one while another is pending, or a device that is not `OPEN_DRAIN` and queues one, panics. An open-drain line takes no records.

| Method | What it does |
| --- | --- |
| `pulse(cx, at, level, width)` | A level that held for `width` picoseconds ended at `at`. |
| `idle(cx, at, level)` | The line has rested at `level`, `IDLE`'s level, for `IDLE`'s time, at `at`. |

The WS2812 is a pulse target whose line rests low. It reads `pulse` and `idle`, latches at `idle`, and shows its colours as an LED chain. Its draw follows its latched colours. With `DOUT`, it queues each high past its last LED's bits a delay later and stops at each `DOUT` edge. A `pulse` call that `passes()` hands on that high's rise and fall, each a delay later, instead. The DHT22 is an open-drain pulse target whose line rests high. A low of at least 0.8 ms is a start, and it queues its 40-bit reply 30 us after the line rises. [netlist.md](netlist.md#dht22) gives its timings. [engine.md](engine.md#pulse-targets) gives what the engine keeps, and [engine.md](engine.md#records) gives the WS2812's windows.

## Serial

A serial module's port runs at one speed on two pins. `SerialOut` holds the bytes a device sends, 8N1. The device stops at each `due()`, calls `step()` and drives its pin at `level()`. `send` adds bytes after the ones on their way. `SerialIn` turns the level changes of a pin into bytes. The device calls `read(by)` and then `line(at, level)` at each change in `input`, and `read` at the end of each `run_until`, since a byte whose last bits are high ends with no change. The NEO-6M uses both.

## SPI targets

An `SpiTarget` is a device on an SPI bus. The engine takes each `Spi` record whose CS and SCLK sit on the device's pins. It drops one while the device's reset pin reads low, and one whose lanes sit on other nets than the device's data pins, which is `chip.link_miswired` at the first time. The device sees each other transaction whole, with its phases, data, lanes and whether CS is held at its end.

A transaction's `miso` says what the host reads back on MISO, D1: nothing, one byte beside each data byte in full duplex, or a number of bytes in a read phase after the data. Before `transaction`, the engine asks `answer` for each byte the host reads, in order. A byte no device answers reads `0xFF`, and where two devices answer one byte, a bit reads low when either drives it low.

| Method | What it does |
| --- | --- |
| `transaction(cx, at, spi)` | A transaction that ended at `at`. |
| `answer(cx, at, phases, data, index)` | The byte it shifts out after `phases` and `index` bytes of the data stage, where `data` is what the host sent before that byte. `None` by default, which leaves MISO alone. |

The engine walks a landing's records on the concrete device, so a transaction's bytes and pixels never cross a call through a trait object.

## PWM pins

A `DutyTarget` has a PWM input pin. The engine gives it each `Duty` record on that pin's line whose levels it reads, as [diagnostics.md](diagnostics.md#chiplink_levels) says. The ST77916's `BLK` is one, and so is the ST7789's `BL`, and the duty is the backlight in the screen's `Panel`.

| Method | What it does |
| --- | --- |
| `duty(cx, at, duty)` | The duty a chip set at `at`: `duty` of `2^resolution` steps at `hz`. `None` when the chip's pin stopped carrying the PWM at `at` and is a plain level again. |

A device on two buses takes a pair of engines. The ST77916 and the ST7789 take the SPI engine and the PWM pin.

## Replays

A replay is a part that plays recorded transactions onto its pins: `spi_replay` sends `Spi` records, and `pulses_replay` sends `Pulses` records. The records are the part's netlist data, so the engine's replay engine holds them, shared by every copy, and sends each at its end, at a stop with `record` set. The device is the pins. It drives them at their idle levels for the whole run: `CS` high and `SCLK` and `D0` to `D3` low, or `OUT` at the part's `idle`.

## The air

`orbe_model::air` holds what radio stations trade on the air. A station is a chip whose radio implements the air calls in [mcu.md](mcu.md#the-air), or the netlist's network. The engine routes frames between them, as [engine.md](engine.md#the-air) says.

- `Channel` is a 2.4 GHz channel, 1 to 14, 20 MHz wide.
- `Rate` is the rate a frame goes at: 1 Mb/s DSSS, 2 Mb/s DSSS and 5.5 or 11 Mb/s CCK each with a long or short `Preamble`, ERP-OFDM 6 to 54 Mb/s, or HT-mixed MCS 0 to 7 at 20 MHz with the 800 ns guard interval.
- `Rate::airtime(len)` is the picoseconds a frame whose PSDU is `len` octets, its MPDU and the 4-octet FCS, takes on the air. It is TXTIME from the PLCP formulas of IEEE 802.11-2020 clauses 15 to 19, with the 6 us signal extension of the 2.4 GHz band after an OFDM or HT frame.
- `AirFrame` is one frame: its `start` at the first preamble symbol, its `end` where its airtime ends, its channel, its rate, and its MPDU, header and body as a sniffer sees them, ciphertext included, without the FCS. Copies and receivers share the bytes.
- `Signal` is the RSSI and the noise floor a receiver hears a frame at, in dBm.
- `Ack` is whether a frame was acknowledged. The acknowledgement is an answer at the frame's landing, not a frame on the air.

## Events

A device's row declares each event it takes: its name, the netlist field that schedules it, and its fields, each an integer with a span or a bool. A part's netlist schedules events on that field, and a session applies one as `Setting::Event`. The engine checks the fields and delivers the event to `event` at its time. A row whose events or fields repeat a name does not compile.

## Not built yet

Nothing loads a device at run time. A built-in device is linked into the engine. The contract keeps loading possible later: a device file imports only `orbe_model` and `std`, and each call takes `cx` so a host can pass a context across a boundary. Not built: a macro that exports a device, a WebAssembly adapter and its host, commands that create, build and test a device, a browser loader, limits on a loaded device, and model items in the registry.
