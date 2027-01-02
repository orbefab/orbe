# Netlist v1

A netlist is fully resolved JSON. `version` is 1. [Version](#version) says which changes keep it. Every field is required except the top-level `world`, and an unknown field is an error. Nothing is filled in by default. A netlist without `world` declares no world quantity, as [World](#world) says.

The netlist is the engine's input. Data a part needs lives inside the document, with one exception. A large input, such as an `esp32s3` part's firmware or its mask ROM, is a blob, which the document names by its SHA-256 and length, as [Blobs](#blobs) says.

Values are SI numbers. `unit` must already be the field's unit. Integer values are the exception. A time in `ps` sits on the engine's picosecond timeline, and a count is in `1`.

## Document

`packages/engine/tests/circuits/divider/netlist.json` is a 5 V source across `vin` and `gnd`, 1000 ohm from `vin` to `vout`, and 2000 ohm from `vout` to `gnd`.

```json
{
  "version": 1,
  "seed": 0,
  "analysis": { "op": {} },
  "ground": "gnd",
  "nets": ["gnd", "vin", "vout"],
  "parts": [
    {
      "name": "v1",
      "kind": "voltage_source",
      "pins": { "p": "vin", "n": "gnd" },
      "voltage": { "value": 5.0, "unit": "V" }
    },
    {
      "name": "r1",
      "kind": "resistor",
      "pins": { "a": "vin", "b": "vout" },
      "resistance": {
        "value": 1000.0,
        "unit": "ohm"
      },
      "ratings": { "power": null }
    },
    {
      "name": "r2",
      "kind": "resistor",
      "pins": { "a": "vout", "b": "gnd" },
      "resistance": { "value": 2000.0, "unit": "ohm" },
      "ratings": { "power": null }
    }
  ]
}
```

## Fields

`version` is `1`. Any number this engine does not read yields only `netlist.version`, even when the rest of the document is valid.

`seed` is an unsigned integer. The manifest records it. It moves switch bounce edges and nothing else. An operating point, and a run whose every `bounce` is `null`, do not depend on it.

`analysis` is `{"op": {}}` or `{"transient": {...}}`, described in [Transient analysis](#transient-analysis). The `op` object must be empty. A string such as `"op"` is `netlist.syntax`.

`ground` names one entry of `nets`. That net is held at 0 V. A name absent from `nets` is `netlist.ground`.

`nets` lists every net name. `parts` lists every part.

`world` is optional. It holds the world quantities the netlist declares, as [World](#world) says.

`network` is optional. It sets the access point and the subnet radio chips reach, as [Network](#network) says.

`open` is optional. It lists nets a part's design leaves open, such as a board's unused `AREF`, and `net.floating` leaves each of them out. A name absent from `nets` is `netlist.unknown_net`. The scene reader writes it from each part's `open` pins.

`scene_pins` is optional. It lists each net that a pin of one of the scene's own parts is on, though its name is of a pin inside a part, with more than one `__`, such as `hub__BMP__VCC` for the 3.3 V a part of the user's own passes on to the module inside it, or `uno__usb__VBUS` for the 5 V of a cable in an Uno's USB socket. An I2C bus of whole bytes then holds that net's voltage to the reading bar, as [avr.md](avr.md#i2c-records) says. A name absent from `nets` is `netlist.unknown_net`. The scene reader writes it only when there is such a net.

`modules` is optional. It gives the supply and ground pins of each scene part whose engine parts have none, such as a relay module, `{"relay": {"supplies": [{"VCC": "v5"}], "ground": "GND"}}`. A supply under its ground there warns [`rating.supply_reversed`](diagnostics.md#ratingsupply_reversed), when a diode, an LED or a transistor in the part works one way round only. The pins of one entry of `supplies` stand in for each other. A name absent from `nets` is `netlist.unknown_net`. The scene reader writes it from the part's own pins `VCC`, `VDD`, `VIN`, `5V` and `3V3`, then `LV`, then `HV`, and `GND` or `VSS`, each where an engine part of the module sits on that pin's net. It leaves out a part with a chip, an op-amp, a temperature sensor, a regulator or a source in it, which has pins of its own to judge.

`wiring` is optional. It maps net names to the farads the scene's wiring adds to each net, `{"sda": 3.65e-11}`, which only the edge check reads and never the solver, as [diagnostics.md](diagnostics.md#netslow_edge) says. The scene reader writes it for each net that joins two of the scene's own parts, a breadboard aside, from each wire on the net by its kind and the length it gives, or else the distance between its ends in the layout, each end a hole or the nearest lead tip of a part the layout places, as the viewer draws the wire, and each breadboard strip the net reaches by the board's `holes.wiring`, so a net the maker wires with no allowance, such as a header in a socket, is there with 0. With `wiring` the edge check judges only the nets it names, so a line inside one part's design is that part's to get right. Without it the check judges every net, with no wiring. A name absent from `nets` is `netlist.unknown_net`, and a value that is negative or not finite is `netlist.value`.

`pin_capacitance` is optional. It maps part names to the farads each chip pin of that part adds to a line, `{"u1": 2e-12}`, which only the edge check reads and never the solver. The scene reader writes it from each part's `model.pin_capacitance`, which it takes out of the part, so no kind reads it. A chip it leaves out counts 10 pF. A name that is no part, or a value that is negative or not finite, is `netlist.value`.

The engine stores ground first and sorts the other nets by name. It sorts parts by name. Reordering `nets` or `parts` in the JSON does not change observations or diagnostics.

### Typical switch points

A chip's `input_threshold.low` and `input_threshold.high` are its guaranteed `VIL` and `VIH`, each in the unit its kind takes. Each may carry `typical`, a `{ "value", "unit" }` in the same unit, the switch point of a typical part: `low.typical` where a falling level reads low, and `high.typical` where a rising one reads high. Both or neither are given, and `low` ≤ `low.typical` ≤ `high.typical` ≤ `high`. Anything else is `netlist.value` with rule `typical` on the field. With them, the chip switches at the typical points, and a driven input held between `low` and `high` warns [`chip.input_level`](diagnostics.md#chipinput_level) once per pin. Without them it switches at `low` and `high` and checks no band. A card whose thresholds are already typical, such as the ATmega328P's, gives none.

## Transient analysis

`packages/engine/tests/circuits/rc-switch/netlist.json` charges a 1 uF capacitor through a switch and 10 kohm, with a 10 kohm bleeder, then lets it discharge.

```json
"analysis": { "transient": { "stop_ps": 81000000000, "max_step_ps": 20000000, "grid_ps": 20000000 } }
```

| Field | Meaning |
| --- | --- |
| `stop_ps` | The run ends at this time, in picoseconds. |
| `max_step_ps` | No time step is longer, in picoseconds. |
| `grid_ps` | The trace has a row at every multiple of it, in picoseconds. |

All three are JSON integers, like `seed`. They are the scenario's choices, so they carry no unit. A float, a negative number, or a missing field is `netlist.syntax`. `stop_ps` must be greater than 0. `max_step_ps` must be at least 1000 and at most `stop_ps`. `grid_ps` must be at least 1000 and at most `stop_ps`. A break is `netlist.analysis` with the field and the rule.

The rows are t = 0, every multiple of `grid_ps` before `stop_ps`, and `stop_ps`. That is `ceil(stop_ps / grid_ps) + 1` rows. `stop_ps` need not be a multiple of `grid_ps`. The grid never changes the steps, and the longest step is at most `max_step_ps`. A row is a point sample of the solution at its time, solved from the last accepted step and never accepted, as [engine.md](engine.md#rows) says. Between the rows, `envelope.f64` holds each column's minimum and maximum over the two rows, every accepted step between them and the restart solve at each edge there. [run-folder.md](run-folder.md#traces) says how to read them and how to pick `grid_ps`. A dense switch or source schedule costs steps, not rows, and can hit the run's step limit.

The run solves the operating point at t = 0 first, with every capacitor open or held at its `initial` voltage, every switch at its `initial` contact, and every source at its value at t = 0, which is a waveform's `initial`. That is the initial condition. Then it steps to `stop_ps`. Every switch edge, every source jump, and every potentiometer move before `stop_ps` takes effect at its picosecond. [engine.md](engine.md) describes how the engine steps there, how it finds chip events, and how accurate it is.

## World

The world is the room the circuit sits in. Its quantities are a closed table, extended by a new engine version's rows, never by a netlist.

| Quantity | Unit | Range | A scene's default |
| --- | --- | --- | --- |
| `temperature` | `degC` | -40 to 125 | 25 |
| `humidity` | `%RH` | 0 to 100 | 50 |
| `light` | `lx` | 0 to 100000 | 300 |
| `pressure` | `Pa` | 30000 to 110000 | 101325 |

`world` maps each quantity the netlist declares to a value object or a `steps` waveform in the quantity's unit, as a potentiometer's `position` is. A value holds at every time. A `steps` waveform holds `initial`, then each event's `level` from its `t_ps` on. A quantity the netlist leaves out has no value, no part may read it, and the run writes no column for it. `{}` declares none, as a missing `world` does.

```json
"world": {
  "temperature": { "value": 25.0, "unit": "degC" },
  "light": {
    "kind": "steps",
    "initial": { "value": 300.0, "unit": "lx" },
    "events": [{ "t_ps": 20000000000, "level": { "value": 50.0, "unit": "lx" } }]
  }
}
```

A name the table lacks is `netlist.world` with rule `unknown`, field `world`. Each value is inside its quantity's range, both ends included. One outside is `netlist.value` with rule `range` on ref `#world.<quantity>`, field `value`, `initial` or `events[k].level`. A different unit is `netlist.unit` on the same ref and field. An event that breaks a schedule rule is `netlist.schedule` on ref `#world.<quantity>` and field `events`. The rules are a `steps` source's: `at_zero`, `not_increasing`, `same_state` and `too_close`, so two changes of one quantity are at least 2000 ps apart. A repeated name, and a `kind` other than `steps`, are `netlist.syntax`.

Every change is a jump, as a `steps` source's is. A row at its time holds the value from before it, and the restart solve there holds the new one. A run writes one trace column per declared quantity, `#world.<quantity>` in its unit, after every part's quantities, and the operating point holds it too. A netlist that declares none writes the trace it wrote before the world existed.

A part whose device reads the world, such as a [`dht22`](#dht22), reads each quantity its device declares. A netlist with such a part must declare those quantities. One it leaves out is `netlist.world` with rule `undeclared` on the part and field `kind`, and the part is dropped. An [`atmega328p`](#atmega328p) reads `temperature` at each sample of its temperature sensor when the netlist declares it, and 25 °C when it does not, so it needs none.

### World-driven fields

A part field that the world drives holds `{"kind": "world", "quantity": ..., "curve": ...}` in place of its value object. The field then has a value on each interval of the quantity's schedule: the curve at the quantity's value there. Its changes are the quantity's changes. A resistor's `resistance` and an `analog_temp_sensor`'s `output_voltage` and `output_resistance` are such fields.

```json
"resistance": {
  "kind": "world",
  "quantity": "light",
  "curve": {
    "kind": "power",
    "x": { "value": 10.0, "unit": "lx" },
    "y": { "value": 10000.0, "unit": "ohm" },
    "exponent": { "value": -1.0, "unit": "1" },
    "max": { "value": 1000000.0, "unit": "ohm" }
  }
}
```

A curve reads the quantity's value `w`. `x`, `x0` and `x1` are in the quantity's unit, and `y`, `y0`, `y1`, `max`, `below` and `above` in the field's.

| `kind` | Value | Fields | For |
| --- | --- | --- | --- |
| `power` | `y * (w / x)^exponent`, at most `max` | `x`, `y`, `exponent` in `1`, `max` | a light-dependent resistor, whose dark resistance is `max` |
| `beta` | `y * exp(beta * (1 / (w + 273.15) - 1 / (x + 273.15)))` | `x`, `y`, `beta` in `K` | an NTC thermistor's B equation, on `temperature` only |
| `steinhart_hart` | `y * exp(a + b / T + c / T^2 + d / T^3)` with `T = w + 273.15` | `y`, `a` in `1`, `b` in `K`, `c` in `K^2`, `d` in `K^3` | an NTC thermistor's extended Steinhart-Hart curve, on `temperature` only |
| `linear` | the line through `(x0, y0)` and `(x1, y1)` | `x0`, `y0`, `x1`, `y1` | a sensor with a linear output, such as an LM35's 10 mV per degC |
| `step` | `below` for `w <= x`, `above` for `w > x` | `x`, `below`, `above` | a parameter tabulated over two contiguous ranges, such as the TMP36's load regulation below and above 105 degC |

Each curve is monotonic in `w` over the range of a quantity it may read, except `steinhart_hart`, which may have interior extrema. A `beta`, `linear` or `step` curve is monotonic for every `w` it may read. A `power` curve is monotonic only where `w / x` is not negative, so it reads only a quantity whose range does not go below 0, `light`, `humidity` or `pressure`. At `w` 0 a negative exponent makes `y * (w / x)^exponent` infinite, and the curve is `max` there, the dark resistance of a light-dependent resistor. Any other value above `max` is `max` too. A value that is not a number is never capped. Parse checks the field's own rule at both ends of the quantity's range (and at any interior stationary point of a `steinhart_hart` curve), so every value a schedule or a session can set keeps it. An end that breaks it is `netlist.value` on field `<field>.curve at <end> <unit>`, such as `resistance.curve at 0.0 lx`, with the field's rule, or rule `finite` when the curve is not finite there, such as a `power` curve with `y` 0 and a negative exponent at 0 lx. A `power` curve on `temperature` is `netlist.world` with rule `non_negative` on field `<field>.curve.kind`. A quantity the netlist does not declare is `netlist.world` with rule `undeclared` on field `<field>.quantity`, and a name the table lacks is rule `unknown` there. A `beta` or `steinhart_hart` curve on another quantity is `netlist.world` with rule `temperature` on field `<field>.curve.kind`. A `power` curve's `x` at or below 0 is `netlist.value` with rule `positive`. A `step` curve's `x` outside its quantity's range is `netlist.value` with rule `range`. A `linear` curve whose `x1` equals its `x0` is `netlist.value` with rule `distinct`. A unit that is not the one the table above names is `netlist.unit` on field `<field>.curve.<name>`. An unknown `kind`, a missing field and an unknown field are `netlist.syntax`.

## Network

`network` is one access point on the air and the subnet behind it, which `orbe-net` runs. A scene's `network` writes it. A netlist without it builds no air, and its runs are the runs it had before the air existed. An `esp32s3` or an `esp32` in a netlist with it is built with its radio, as [esp32s3.md](esp32s3.md#the-wi-fi-radio) and [esp32.md](esp32.md#wi-fi) say.

```json
"network": {
  "ssid": "orbe-lab",
  "bssid": "02:6f:72:62:65:01",
  "channel": 6,
  "passphrase": "breadboard",
  "epoch_s": 1773480360,
  "up": true,
  "rssi_dbm": -50,
  "hosts": {
    "plain.orbe.test": {
      "routes": {
        "GET /config": { "json": { "interval_s": 5 } },
        "POST /readings": { "status": 201, "body": "ok" }
      }
    },
    "api.orbe.test": {
      "tls": true,
      "routes": {
        "POST /readings": { "status": 201, "body": "ok" }
      }
    }
  },
  "mqtt": {
    "host": "mqtt.orbe.test",
    "retained": { "cmd/relay": "off" }
  }
}
```

`ssid` is 1 to 32 bytes. `bssid` is six hex octets joined by `:`, an individual address. `channel` is a 2.4 GHz channel, 1 to 14. With `passphrase`, 8 to 63 characters from space to `~`, the access point asks for WPA2-PSK with CCMP-128. Without it the network is open. `epoch_s` is the seconds from 1970-01-01T00:00:00Z that the network's clock reads at t = 0, at most 253383854055, and 1767225600, 2026-01-01T00:00:00Z, without it. The subnet is `192.168.1.0/24`, with the router at `.1` and leases from `.100`. A station that takes no lease in an association and sends from another host address of the subnet, as a sketch with a static address does, holds that address and has joined with it, whatever lease it took in an earlier association. The router answers its own address and forwards nothing, so a packet or ARP request for any other address goes nowhere, and its row is `unreachable`. `up` is false for an access point that starts down: it sends no beacon and answers no frame until a session brings it up. It is true without it. `rssi_dbm` is the signal strength, -100 to -20 dBm, that each station's radio reports for a frame from the access point, and the access point for a frame from a station. It is -50 without it. A frame is heard at any value. A frame between two stations is heard at -50.

`hosts` maps a hostname to the routes that host serves. Without it the router serves no HTTP. `tls` is false when omitted: the host is plain HTTP on port 80 and nothing on 443. `tls` true serves HTTPS on port 443 and nothing on 80. There is no port field and no response-header field. A route key is `METHOD /path`. The method is `GET`, `POST`, `PUT`, `PATCH`, `DELETE` or `HEAD`. The path starts with `/` and has no `?` or space. The same route key twice is refused. `status` is 100 to 599, and 200 when omitted. A 1xx, 204 or 304 route has no `body` or `json`, since that status sends none (RFC 9110 6.4.1). The body is `body`, a string, or `json`, any JSON value stored as its compact text, and `null` is the JSON value `null`. A route has one of them. Neither leaves the body empty. Every host name resolves to the router.

A hostname is an RFC 1035 name: each label starts with a letter, then letters, digits or `-`, and ends with a letter or digit. A `.local` name is refused, because mDNS is not served; use `.test`. The same host twice is refused, including the same spelling and two spellings that differ only in case.

`mqtt` is the broker. Without it there is no broker. `host` is its hostname, which resolves to the router, and the broker listens on port 1883. `retained` maps a topic to the payload a later subscriber is given. A retained topic is non-empty and has no `+`, `#` or NUL, and its payload is non-empty, since an empty retained payload clears the topic. The same topic twice is refused. Without `retained` nothing is retained.

A field out of its range, a missing field and an unknown field are `netlist.syntax`. A missing, unknown or wrong-type field is reported at its own path. A value out of its rule is reported at `network`, and the message names the field, what it allows, and its line and column.

## Names

A name is an ASCII letter, then ASCII letters, digits, or `_`, from 1 to 64 bytes.

A part named `net` is `netlist.name` with problem `reserved`. Pin, unit, and value checks on that part are still reported. A name that fails the grammar is `netlist.name` and those checks are not run, because the part has no ref. A net may be named `net`.

Two nets, or two parts, with the same name are `netlist.duplicate`. The ref is `#net.<name>` or `#<part>`. Pin, unit, and value checks on a duplicate part are still reported.

## Parts

`kind` selects the part. Pin keys must be exactly that kind's pin names. A missing or extra key is `netlist.pins`. An extra key that is a legal name and names a net absent from `nets` is also `netlist.unknown_net`.

### Resistor

`kind` is `resistor`. Pins are `a` and `b`, in that order for the sign rule.

`resistance.value` is in `ohm`, greater than 0, and its reciprocal must be finite. `resistance` may instead be a world-driven field, as [World-driven fields](#world-driven-fields) says, which keeps the same rule at both ends of its quantity's range. Zero or a negative value is `netlist.value` with rule `positive`. A positive value whose reciprocal overflows is `netlist.value` with rule `finite_reciprocal`. A different unit is `netlist.unit`. A number outside the f64 range is `netlist.syntax`.

`ratings` holds `power`, and may hold `voltage`. See [Ratings](#ratings).

### Potentiometer

`kind` is `potentiometer`. Pins are `a`, `wiper`, and `b`, in that order. `a` to `wiper` is `position * resistance`. `wiper` to `b` is `(1 - position) * resistance`.

`resistance` follows the resistor's rules, unit `ohm`. `position` is a value in `1`, greater than 0 and less than 1, or a `steps` waveform in `1`, described in [Source waveforms](#source-waveforms). A value at 0 or 1, or outside that range, is `netlist.value` with rule `fraction` on field `position`. A `steps` level that breaks it uses that level's field, such as `position.initial` or `position.events[0].level`. A different unit is `netlist.unit` on that field. A `kind` of `step` or `pulse`, or any other kind, is `netlist.syntax`.

A `steps` position follows the `steps` schedule rules on field `position.events`. An event moves the wiper, and the row at that time holds the position from before it.

`span` is optional, a value in `1`, greater than 0 and less than 1. It makes the part a sensing element fed through a fixed resistor, such as a soil fork under its pull-up. `a` to `wiper` is then all of `resistance`, whatever the position. `wiper` to `b` is `resistance * (1 / (position * span) - 1)`, which puts an unloaded wiper `position * span` of the way from `a` to `b`, and is open at position 0. The position runs from 0 to 1 with both ends included, and one outside is `netlist.value` with rule `range`. A `span` outside its own range is rule `fraction` on field `span`.

Each leg must be positive, and its reciprocal must be finite, the same check as `resistance`. A leg that breaks it is `netlist.value` on field `resistance`, and `value` is that leg.

`ratings` is optional. When present it holds `voltage`, a positive value object in `V` or `null`, which bounds `|V(b) - V(a)|` on every sample and warns `rating.voltage` past it. It has no `i`, `v`, or `p`. Both legs are DC paths.

### Voltage source

`kind` is `voltage_source`. Pins are `p` and `n`. With no `series_resistance`, the source sets `V(p) - V(n)` equal to `voltage`.

`voltage` is a value in `V`, which may be any finite number, including 0 and negative values. Or it is a waveform in `V`, described in [Source waveforms](#source-waveforms). A different unit is `netlist.unit`.

`series_resistance` is optional. When present, it is a value in `ohm` that follows the resistance rules (greater than 0, finite reciprocal). The source then sets `V(p) - V(n) = voltage + series_resistance * i`, where `i` is the branch current entering `p` and leaving `n` (so sourcing current out of `p` drops the terminal voltage by `series_resistance * |i|`). A value of 0 or below is `netlist.value` with rule `positive` on `series_resistance`, and a wrong unit is `netlist.unit` on that field.

`current_limit` is optional, a value in `A` greater than 0. It is the most the source gives out of `p`, as a USB port's power switch does. Under a heavier load it holds that current and its voltage falls. With `L` the limit and `sp` as in [Linear regulator](#linear-regulator), `V(p) - V(n)` is `0.5 V * sp((-i - L) / (1e-3 * L))` under the voltage above, so a short across 5 V draws about 1% more than `L`. Current into `p` has no limit. A source without the field gives any current.

`limit_capacitance` is optional, a value in `F` greater than 0. It is the time a real limit takes to act, in which the source gives any current. The current past `L` charges this capacitance, and `V(p) - V(n)` falls by the charge over the capacitance until the law above holds it. So a limit takes about `C * V / (I - L)` to take a voltage `V` away at a load `I`, and the voltage comes back at the same pace once the load falls. `i`, `p` and `ratings.current` count all of the current. A source without the field limits at once.

`output_capacitor` is optional, the capacitor a supply holds across its own output. It is an object with `capacitance` in `F` and `series_resistance` in `ohm`, both greater than 0, with the law of a [capacitor](#capacitor) whose `initial` is `null`. It carries what a load draws past `current_limit` for as long as its charge lasts. Its current is its own, so `i`, `p` and `ratings.current` leave it out.

`p` and `n` must be on two nets. A source with both on one net is `net.short`, an error, because no solve can hold one net apart from itself.

`ratings` is optional. When present it holds `current`, the most the supply delivers, which bounds `|i|`. A netlist without the object leaves the source unrated, as one written before sources had ratings does. See [Ratings](#ratings).

### Current source

`kind` is `current_source`. Pins are `p` and `n`. The source's `current` leaves it at `p`, flows through the circuit, and returns at `n`. `packages/engine/tests/circuits/i-divider` drives 1 mA into 1 kohm parallel to 2 kohm.

```json
{
  "name": "i1",
  "kind": "current_source",
  "pins": { "p": "vt", "n": "gnd" },
  "current": { "value": 0.001, "unit": "A" }
}
```

`current` is a value in `A`, any finite number, or a waveform in `A`. A different unit is `netlist.unit`. Source stepping scales it, as it scales a voltage source.

A current source has no `ratings` field. It joins no DC path. A net reached only through current sources and capacitors without an `initial` voltage is `net.floating`, and only gmin holds it: 1 mA into such a net reads 1e9 V. A resistor to ground closes the loop.

### Source waveforms

A source's `voltage` or `current` is a value object, which holds at every time, or an object with `kind`, which changes. Its levels are values in the source's unit, any finite number. Its times are JSON integers in picoseconds, like `stop_ps`. They are the scenario's choices, so they carry no unit.

A step holds `initial` until `at_ps`, then `final`.

```json
"voltage": {
  "kind": "step",
  "initial": { "value": 0.0, "unit": "V" },
  "final": { "value": 5.0, "unit": "V" },
  "at_ps": 1000000000
}
```

A `steps` waveform holds `initial`, then each event's `level` from its `t_ps` on. `events` may be empty, and then the waveform holds `initial` at every time, the same as a value object. `packages/engine/tests/circuits/v-steps` steps from 0 V to 5 V at 99.5 ns and to 1 V at 9.9995 us.

```json
"voltage": {
  "kind": "steps",
  "initial": { "value": 0.0, "unit": "V" },
  "events": [
    { "t_ps": 2000, "level": { "value": 5.0, "unit": "V" } },
    { "t_ps": 4000, "level": { "value": 1.0, "unit": "V" } }
  ]
}
```

An event that breaks a schedule rule is `netlist.schedule` on field `voltage.events` or `current.events`. The rules are the switch's, and a level has no bounce window. `same_state` means the event's SI value equals the level in force. `too_close` means the event is less than 2000 ps after the previous one. `overflow` does not fire: adding no window to a time cannot pass the largest time.

A pulse holds `initial` until `delay_ps`, then `pulsed` for `width_ps`, then `initial` until the next period, every `period_ps`. `packages/engine/tests/circuits/current-pulse` uses this one. A single pulse is one whose next rise is past `stop_ps`.

```json
"current": {
  "kind": "pulse",
  "initial": { "value": 0.0002, "unit": "A" },
  "pulsed": { "value": 0.001, "unit": "A" },
  "delay_ps": 1000000000,
  "width_ps": 2000000000,
  "period_ps": 5000000000
}
```

A `serial` waveform holds `mark` while idle and for a 1 bit, and `space` for a start bit and a 0 bit. Each event sends `bytes` back to back from `t_ps`, in frame `8N1`, at `baud` bits per second. `packages/engine/tests/circuits/v-serial` sends the byte 49 at 9600 baud from 1 ms. `packages/engine/tests/circuits/atmega-serial-echo` is the chip example that uses this source.

```json
"voltage": {
  "kind": "serial",
  "mark": { "value": 5.0, "unit": "V" },
  "space": { "value": 0.0, "unit": "V" },
  "events": [
    { "t_ps": 1000000000, "baud": 9600, "frame": "8N1", "bytes": [49] }
  ]
}
```

Bit boundary `i` of an event is `t_ps + floor(i * 10^12 / baud)` picoseconds, computed in 128-bit arithmetic. Boundary 0 is the event's `t_ps`. Frame `j` of the event occupies boundaries `10j` through `10j + 10`. Bit 0 of a frame is the start bit, at `space`. Bits 1 to 8 are the data byte, least significant bit first, `mark` for a 1 and `space` for a 0. Bit 9 is the stop bit, at `mark`. The line holds `mark` at t = 0 and between events. A jump is drawn only where the level changes, so two equal bits in a row are one held level, and the frame end is not a jump. The stop bit and the idle line are both `mark`.

An event that breaks a schedule rule is `netlist.schedule` on field `voltage.events` or `current.events`.

- `at_zero`: `t_ps` is 0.
- `not_increasing`: `t_ps` is not after the previous event's `t_ps`.
- `same_state`: `bytes` is empty, so the event does not change the level.
- `overlap`: `t_ps` is before the previous event ends. The message names that end in picoseconds. An event that starts exactly when the previous one ends is legal.
- `overflow`: the event's end does not fit in an unsigned 64-bit integer. Later events of that source are not checked. An event whose end does not fit is `overflow` even when its `t_ps` is also before the previous end, and `overlap` is not also reported.

`baud` above 500000000 is `netlist.waveform` with rule `too_close` on field `voltage.events[k].baud` or `current.events[k].baud`. A bit at 500000000 baud is 2000 ps, and a shorter bit is under the gap two jumps of one source must keep. `mark` and `space` with the same SI value are `netlist.waveform` with rule `equal` on field `voltage.space` or `current.space`. The message says the two levels are equal, and `data.value` is 0. A `baud` of 0, a byte above 255, a float `baud`, and a `frame` other than `8N1` are `netlist.syntax`.

Every change is an ideal jump. The level on the interval that ends at a jump is the old one, so a trace row at the time of a jump holds it. A jump at `stop_ps` leaves the last row on the old level. The operating point holds `initial` for a `step`, a `pulse`, or `steps`, and `mark` for `serial`. An operating point run reads only that.

A `step` or `pulse` time that breaks a rule is `netlist.waveform`, with its dotted field, such as `current.width_ps`, and the rule. Every broken rule is reported.

- `at_zero`: `at_ps` or `delay_ps` is 0. The operating point already holds `initial` there.
- `too_close`: `width_ps` is under 2000, or `period_ps` is under `width_ps` plus 2000. Two jumps of one source are at least 2 ns apart, as two edges of one switch are.
- `overflow`: `delay_ps` plus `width_ps` does not fit in an unsigned 64-bit integer.

A `step` or a `pulse` jump between equal levels is still a jump. A `serial` waveform whose `mark` and `space` are equal is `netlist.waveform` with `equal`. A `steps` event whose level equals the level in force is `netlist.schedule` with `same_state`, and so is a `serial` event with no bytes. A missing or unknown key, a float or negative time, a `kind` other than `step`, `pulse`, `steps`, or `serial`, and an object with both `value` and `kind` are `netlist.syntax`. A level in the wrong unit is `netlist.unit` with its dotted field, such as `current.pulsed` or `voltage.events[2].level`. `steps` times and `serial` event times are `netlist.schedule`, not `netlist.waveform`.

### Capacitor

`kind` is `capacitor`. Pins are `a` and `b`.

`capacitance.value` is in `F`. It follows the resistance rules. It must be greater than 0, and its reciprocal must be finite.

`series_resistance` is optional. When present, it is a value in `ohm`, or a dissipation factor `tan_delta`, in `1`, with the `frequency` it is stated at, in `Hz`. The resistance is then `tan_delta / (2 pi frequency capacitance)` at the capacitance in force, so it follows the `capacitance` a part sets. Either way it follows the resistance rules. It must be greater than 0, and its reciprocal must be finite. A `tan_delta` or `frequency` of 0 or below is `netlist.value` with rule `positive` on `series_resistance.tan_delta` or `series_resistance.frequency`, and a resistance whose reciprocal is not finite is rule `finite_reciprocal` on `series_resistance.tan_delta`.

```json
"series_resistance": { "tan_delta": { "value": 0.2, "unit": "1" }, "frequency": { "value": 120, "unit": "Hz" } }
```

It runs from `a` to an internal node, and the capacitance runs from that node to `b`. The internal node is not observed. `#c1.v` is still `V(a) - V(b)`, and `#c1.i` is the current entering `a`. A missing key leaves the capacitance between `a` and `b`, with no internal node, which is the ideal capacitor. A value of 0 or below is `netlist.value` with rule `positive` on `series_resistance`. A wrong unit is `netlist.unit` with that field.

`initial` is required. It is a value in `V`, any finite number, or `null`.

```json
"initial": { "value": 0.0, "unit": "V" }
```

A capacitor with `"initial": null` is open at the operating point, so `#c1.i` is 0 there. A capacitor with a value is held there, behind a series resistance of 1 fs divided by its capacitance. That resistance is the backward Euler companion of a 1 fs step. With no `series_resistance`, `V(a) - V(b)` is the value plus `#c1.i` times that hold resistance, and `#c1.i` is the current the hold takes. With `series_resistance`, the hold is the voltage across the capacitance, and `V(a) - V(b)` is that voltage plus `#c1.i` times the series resistance and the hold resistance. For 1 uF and 5 mA the held voltage moves by 5 pV. A held capacitor across a voltage source, held capacitors in parallel, and held capacitors in series across a source then solve instead of making the matrix singular. Capacitors in parallel share their current by capacitance. Two in parallel at different values meet at their capacitance-weighted mean, as their charge would. With no `series_resistance`, a held value that disagrees with a voltage source across it draws the difference over the hold resistance, 1e9 A per volt for 1 uF. With one, it draws the difference over the series resistance plus the hold resistance. That current also enters the error estimate of the first steps, so they fall to the 1 ps floor and grow back. It is no rating sample, since no part carries it, as [diagnostics.md](diagnostics.md#ratingcurrent) says. A missing key is `netlist.syntax`. A wrong unit is `netlist.unit` with field `initial`. In a step the current follows from the voltage across the capacitance and the last accepted point.

`ratings` is optional. When present it holds `reverse_voltage`, in `V`: how far `V(a) - V(b)` may sit below 0. Past that, pin `a` warns [`rating.voltage`](diagnostics.md#ratingvoltage), measured over pin `b`. A voltage exactly on the floor is inside. A value of 0 warns on any reverse voltage, and a pin sitting on pin `b` is inside. A negative value is `netlist.value` with rule `non_negative`. A netlist without the object leaves the capacitor unrated, as one written before capacitors had a reverse rating does. `"reverse_voltage": null` is deliberately unrated. A forward voltage has no rating. A missing key inside a present object is `netlist.syntax`.

### Inductor

`kind` is `inductor`. Pins are `a` and `b`.

`inductance.value` is in `H` and `series_resistance.value` is in `ohm`. Each follows the resistance rules. It must be greater than 0, and its reciprocal must be finite.

```json
"inductance": { "value": 0.505, "unit": "H" },
"series_resistance": { "value": 70.0, "unit": "ohm" }
```

The series resistance runs from `a` to an internal node, and the inductance runs from that node to `b`. The internal node is not observed. A coil's winding resistance is its series resistance. The resistance must be greater than 0, so an ideal inductor is a small resistance. At the operating point the inductance is a short, and the part is its series resistance. An inductor has no `initial`. Its current at t = 0 is the operating point's. In a step the current follows from the voltage across the inductance and the last accepted point. `packages/engine/tests/circuits/rl-step` steps 5 V across 0.505 H and 70 ohm.

An inductor has no `ratings` field.

### Relay

`kind` is `relay`. Pins are `coil_a`, `coil_b`, `com`, `no` and `nc`. It is a coil and one changeover contact.

```json
{
  "name": "k1",
  "kind": "relay",
  "pins": { "coil_a": "vcc", "coil_b": "coil", "com": "vcc", "no": "no", "nc": "nc" },
  "inductance": { "value": 0.505, "unit": "H" },
  "coil_resistance": { "value": 70.0, "unit": "ohm" },
  "pull_in_current": { "value": 0.05357142857142857, "unit": "A" },
  "drop_out_current": { "value": 0.007142857142857143, "unit": "A" },
  "on_resistance": { "value": 0.1, "unit": "ohm" },
  "off_resistance": { "value": 100000000.0, "unit": "ohm" }
}
```

`inductance.value` is in `H`. `coil_resistance.value`, `on_resistance.value` and `off_resistance.value` are in `ohm`. `pull_in_current.value` and `drop_out_current.value` are in `A`. Each follows the resistance rules. It must be greater than 0, and its reciprocal must be finite. `drop_out_current` must also be below `pull_in_current`. At or above it is rule `hysteresis` on `drop_out_current`.

The coil is an inductor from `coil_a` to `coil_b`, with `coil_resistance` as its series resistance, as [Inductor](#inductor) describes. The contact joins `com` to `no` through `on_resistance` while it is closed and through `off_resistance` while it is open. It joins `com` to `nc` the other way round. A normally open relay leaves `nc` on a net of its own. The contact closes when the magnitude of the coil current rises above `pull_in_current`, and it opens when the magnitude falls to `drop_out_current` or below. A current of either sign closes it. The engine reads the current across the coil resistance and locates each crossing to the picosecond, as [Chip events](engine.md#chip-events) says. The contact moves there, and the coil current is held across the move.

The contact starts open, and the operating point closes it when the coil current at t = 0 is above `pull_in_current`. A coil current between the two starts open. A contact that moves its own coil current from above pull-in to drop-out or below has no state that agrees with its solve. When its `nc` feeds its own coil and the coil is powered at t = 0, the operating point reports `chip.unsettled`. When the coil is powered later, it holds its current across each move and the contact buzzes.

The model has no armature travel and no contact bounce. Its operate time is the coil current's rise to pull-in, and its release time is the current's fall to drop-out. A real relay adds the armature's travel, a few milliseconds, and its contact bounces. A coil released with no diode across it opens the contact as soon as its current collapses, where a relay sheet gives a release time of milliseconds. The inductance does not change with the armature's position. There is no coil temperature and no arcing. Breaking a coil current through the contact puts that current times `off_resistance` across the coil.

`packages/engine/tests/circuits/relay-switch` is the 5 V high-sensitivity coil of a common 10 A hobby relay. Its sheet gives 70 ohm, a pull-in voltage of at most 75 % of 5 V and a drop-out voltage of at least 10 %, so pull-in is 53.6 mA and drop-out 7.14 mA. The sheet gives no inductance. At 70 ohm with no travel, 0.504943 H reaches pull-in in exactly its 10 ms operate time, and the example rounds that to 0.505 H. A switch grounds the coil at 2 ms and opens at 30 ms. A diode across the coil then carries its current. The contact lights an LED from 12.017 ms to 41.320 ms.

`packages/engine/tests/circuits/relay-flyback` uses that coil, diode and LED, and a 2N3904 in place of the switch. A pin is high from 5 ms to 30 ms and drives the base through 1 kohm, so the transistor sinks the coil. When the pin falls, the collector rises to 5.723 V, the supply plus 0.723 V across the diode, and the diode's current peaks at 65.7 mA. The coil current decays through the diode. The contact closes at 15.927 ms and opens at 40.932 ms, after the pin has fallen. The run accepts 1340 steps after t = 0.

A relay's `ratings` are optional. `current` and `power` bound its coil. `contact_current` bounds the current through the closed contact, as a 10.2 ms `rms` unless it names a `basis`, since a closed contact fails by its heat, and `contact_voltage` the voltage either way across an open one, held for 1 ms or more. Both contact figures are for DC, since a scene's supplies are DC. The model draws no arc, so a contact past them still breaks the circuit cleanly. A relay has `i`, `v` and `p` of its coil, as [Sign rules](#sign-rules) says. Its logic signal is `contact`, described in [Refs](#refs). It is a DC path from `coil_a` to `coil_b`, from `com` to `no`, and from `com` to `nc`, in either state.

### Switch

`kind` is `switch`. Pins are `a` and `b`. It is a resistor whose value follows a contact over time.

```json
{
  "name": "sw1",
  "kind": "switch",
  "pins": { "a": "vbtn", "b": "gnd" },
  "on_resistance": { "value": 0.1, "unit": "ohm" },
  "off_resistance": { "value": 1000000000.0, "unit": "ohm" },
  "initial": "open",
  "events": [
    { "t_ps": 2000000000, "state": "closed" },
    { "t_ps": 12000000000, "state": "open" }
  ],
  "bounce": {
    "window": { "value": 1000000000, "unit": "ps" },
    "max_bounces": { "value": 4, "unit": "1" }
  }
}
```

`on_resistance` applies while the contact is `closed`, and `off_resistance` while it is `open`. Both are in `ohm` and follow the resistance rules.

`initial` is `"open"` or `"closed"`. It is the contact at the operating point.

`events` lists contact changes. Each is `{"t_ps": <integer>, "state": "open" | "closed"}`. The list may be empty. An event that breaks a rule is `netlist.schedule` with its index and the rule.

- `at_zero`: `t_ps` is 0. The operating point already holds `initial` there.
- `same_state`: `state` equals the contact before it.
- `not_increasing`: `t_ps` is not after the previous event's `t_ps`.
- `too_close`: `t_ps` is less than 2000 ps after the event before it. With bounce, it is less than 2000 ps after that event's `t_ps` plus `window`.
- `overflow`: `t_ps` plus `window` does not fit in an unsigned 64-bit integer. Later events of that switch are not checked.

A contact that follows something other than a finger, such as the way a tilt switch leans, has `closed` in place of `initial` and `events`: a value in `1`, 0 for open and 1 for closed. It holds for the whole run, and a session moves it with a `set`, never with a press, with the bounce below at each change. Any other level is `netlist.value` with rule `range`. `closed` beside `initial` or `events` is `netlist.syntax`.

Edges of one switch are always at least 2 ns apart. The oracle's control ramps are 1 ns long, so they never overlap.

`bounce` is `null`, or adds seeded contact bounce after every event. `window` is in `ps`. `max_bounces` is a count in `1`, from 1 to 255. Both take a JSON integer and a source. A float, or a count above 255, is `netlist.syntax`. A value of 0 is `netlist.value` with rule `positive`. `window` must be at least `2 * max_bounces * 2000` ps, room for every drawn edge 2 ns apart. Less is `netlist.value` with rule `bounce_room`.

Bounce is a fixed, integer-only expansion. Event `k` of switch `name` draws from SplitMix64 seeded with `mix(mix(seed ^ fnv1a64(name)) ^ k)`, where `mix` is SplitMix64's output function and `fnv1a64` is 64-bit FNV-1a over the name's bytes. It draws a count `n` from 1 to `max_bounces`, then `2n` values from 0 to `window - 2n * 2000`, sorted. Draw `j`, counted from 1, plus `j * 2000` is the offset of the `j`-th flip after the event. So the contact flips `2n` times within `window` and ends at the event's state. A draw below `m` is the high 64 bits of a 64-bit output times `m`. `packages/engine/scripts/ngspice_refs.py` implements the same steps. The offsets are uniform, which is enough to test exact breakpoints and determinism. They are not a contact physics model.

The contact on the interval that ends at time `t` is the state after every edge strictly before `t`. A trace row at the time of an edge therefore holds the old contact. An edge at `stop_ps` leaves the last row on the old contact. `observations.json` lists every edge at its picosecond.

`ratings` is optional. When present it holds `current`, a positive rating in `A` or `null` (checked against `#<part>.i`), and `voltage`, a positive value object in `V` or `null`, which bounds `|V(a) - V(b)|` on every sample and warns `rating.voltage` past it. A switch is a DC path in either state, because its off resistance is finite.

A detent knob whose two lines each pull low on their own is two switches. On a round display board's knob, each detent pulled exactly one of its two lines low and then released it, and the two lines were never low at the same time. So that knob is not a quadrature encoder, which is its own kind, [Quadrature encoder](#quadrature-encoder). Over two captures sampled about every 100 us, line A was low for 51.2 ms to 130.4 ms over 13 detents and line B for 29.4 ms to 331.7 ms over 18, and the idle time from one release to the next press was 41.7 ms to 9185.6 ms, each to 0.1 ms. Those times are board observations, and they follow how fast a hand turned the knob. Model each line as a `switch` from its pin to `gnd`, beside a 10 kohm pull-up from the pin to the supply. The 10 kohm is read from the board's schematic, R52 and R53, not measured. A detent is one switch's `closed` event and its `open` event the low time later, with `bounce` `null`. Those captures did not record which way the knob turned, so the lines are A and B. A later measurement on the board, a Guition JC3636K718, showed a clockwise detent pulling EC1_B on GPIO1 low and a counter-clockwise one EC1_A on GPIO2, one long low a detent while the other line bounced for only microseconds. Swapping them is swapping the two switches' pins. In a session a detent is two contact inputs on one switch, closed at its time and open at its time plus the low time. An input may ask for a time after now, so both can go in before the detent starts. `packages/engine/tests/circuits/atmega-board-knob` is this model. The [Detent knob](#detent-knob) kind models the same knob as one part that a session turns by detents, with one fixed low time a detent.

### Changeover switch

`kind` is `changeover_switch`. Pins are `a`, `com` and `b`, the legs of a slide or toggle switch in their order along the row. `com` meets one of the other two and stays there until it is moved.

```json
{
  "name": "sw1",
  "kind": "changeover_switch",
  "pins": { "a": "off", "com": "bat", "b": "vin" },
  "on_resistance": { "value": 0.03, "unit": "ohm" },
  "off_resistance": { "value": 100000000.0, "unit": "ohm" },
  "position": { "value": 1, "unit": "1" },
  "open_time": { "value": 1000000000, "unit": "ps" },
  "bounce": { "window": { "value": 2000000000, "unit": "ps" }, "max_bounces": { "value": 2, "unit": "1" } }
}
```

`position` is the leg that `com`, leg 2, meets: 1 for `a` or 3 for `b`. It is a value in `1` or a `steps` waveform in `1`, as a potentiometer's is, and a session's input moves it. Any other value is `netlist.value` with rule `position`.

It opens before it closes, so `a` and `b` never meet. A move opens the old contact at once. The new one closes `open_time` later, a positive integer in `ps`, with the [switch](#switch)'s bounce from there. The next move starts after `open_time` and `bounce.window` have passed, and an earlier `steps` event is `netlist.schedule` with rule `too_close`. Each contact is `on_resistance` closed and `off_resistance` open, by the switch's rules.

Its one quantity is `i`, the current into `com`. `ratings` is optional. When present it holds `current`, a rating in `A` or `null` on `i`, and `voltage`, a value in `V` or `null` on the voltage either way across an open contact, held for 1 ms or more, which warns on `a` or `b` over `com`. It is a DC path from `com` to `a` and to `b` in either position.

It has no ngspice deck. `packages/engine/tests/circuit/changeover_switch.rs` holds it to two `switch` parts with the same times, which `rc-switch` holds to ngspice.

### Load cell

`kind` is `load_cell`, a full bridge of four strain gauges on a bar. Pins are `e_plus`, `e_minus`, `a_plus` and `a_minus`. Every pin is required.

With `strain = zero_balance + rated_output * (weight / capacity)`, the bridge stamps `resistance * (1 - strain)` between `e_plus` and `a_plus` and between `a_minus` and `e_minus`, and `resistance * (1 + strain)` between `a_plus` and `e_minus` and between `e_plus` and `a_minus`. The open bridge therefore gives `V(a_plus) - V(a_minus) = strain * (V(e_plus) - V(e_minus))` and presents `resistance` across both the excitation and signal pairs.

| Field | Unit | Rule |
| --- | --- | --- |
| `resistance` | `ohm` | the resistor's |
| `rated_output` | `1` | greater than 0, else rule `positive` |
| `zero_balance` | `1` | finite |
| `capacity` | `kg` | greater than 0, else rule `positive` |
| `weight` | `kg` | a value object or a `steps` waveform; `strain` must stay within `±0.5`, else rule `range` |
| `ratings.voltage` | `V` | optional `ratings` object; positive value or `null`, bounds `|V(e_plus) - V(e_minus)|` |

A session's input moves `weight` live. A `load_cell` has no `i`, `v`, or `p`. Its DC paths are the four bridge arms. `packages/engine/tests/circuits/load-cell` matches ngspice.

### DC motor

`kind` is `dc_motor`, a brushed DC motor and its shaft. Pins are `a` and `b`. Current into `a` turns the shaft forward.

`motor_constant` is `K`, both the back-EMF per unit of speed and the torque per ampere, since in SI units the two are one number for any motor. The winding runs from `a` through `resistance` and `inductance`, with `loss_resistance` across the inductance when the part has one, then through a source of the back-EMF `u = K ω` to `b`. The shaft is an internal node whose voltage over ground is `u`. The winding current flows into it, and from it to ground sit the inertia as `inertia / K²` farad, the viscous friction as `viscous_friction / K²` siemens, and the friction and load torques as `(friction_torque + load_torque / gear_ratio) / K * tanh(ω / 0.01 rad/s)` ampere. That node's current law is the shaft's `J dω/dt = K i - T(ω)` over `K`. The source takes `u i` from the circuit and the shaft gets `K i ω`, the same power. The inertia's charge holds `½ J ω²`, and the friction's conductance and current take the friction's power, so the motor makes no energy, driving or braking. The shaft sits on ground, not on `b`, because Newton settles a node to a share of its own voltage, and a back-EMF read between two nodes at a few volts carried that slack into the inertia's charge.

| Field | Unit | Rule |
| --- | --- | --- |
| `resistance` | `ohm` | greater than 0, the terminal resistance with the brushes |
| `inductance` | `H` | greater than 0 |
| `loss_resistance` | `ohm` | greater than 0, optional, the iron and eddy losses that damp the winding's ringing |
| `motor_constant` | `V*s/rad` | greater than 0, the same number as the torque per ampere in `N*m/A` |
| `inertia` | `kg*m^2` | greater than 0 |
| `friction_torque` | `N*m` | at least 0 |
| `viscous_friction` | `N*m*s/rad` | at least 0, optional, 0 when left out |
| `load_torque` | `N*m` | at least 0, optional, 0 when left out, on the output shaft |
| `gear_ratio` | `1` | greater than 0, optional, 1 when left out, the rotor's turns in one of the output shaft |

A gearbox divides the speed and multiplies the torque. The shaft above is the rotor's, so `ω`, `inertia` and both frictions are the rotor's, with what the gearbox adds to them there. The wheel, or whatever sits on the output shaft, turns at `ω / gear_ratio`, and `load_torque` is what holds it back there.

At the operating point the inductance is a short and the shaft is held at rest, so a motor starts from 0 rpm and draws its stall current at the first step. The friction has no static part: a shaft below the torque that starts it creeps, at a speed on the scale of 0.01 rad/s that grows as the torque nears the one that starts it. Its quantities are `i`, `v` and `p`, as [Sign rules](#sign-rules) says, and `rpm`, the output shaft's speed `u / K / gear_ratio` in revolutions per minute. It is a DC path from `a` to `b`.

`ratings` is optional. When present it may hold `current`, a value in `A` that bounds `#<part>.i` and is a peak unless it carries a `basis`, and `voltage`, a positive value in `V`, the top of the sheet's operating range. A motor's sheet gives an operating range, not a maximum, so `|V(a) - V(b)|` past it warns `rating.voltage` as outside its operating voltage, checked on every accepted step.

`packages/engine/tests/circuits/dc-motor-start` steps 3 V across the Mabuchi RF-300FA fit from `parts/dc-motor-rf300fa` for 200 ms, then 0 V. It starts at 0.38 A and settles at 3500 rpm on 0.022 A. `packages/engine/tests/circuits/dc-motor-pwm` switches the same motor from a 6 V source through an IRLZ44N with a 1N4007 across it, at 490 Hz and half duty. Both match ngspice.

### H-bridge

`kind` is `h_bridge`, one bridge of a motor driver: two half bridges with one enable. A chip with two bridges, such as the L298 or the TB6612FNG, is two parts on the same supplies. Pins are `vs`, `vcc`, `gnd`, `enable`, `in1`, `in2`, `standby`, `out1`, `out2` and `sense`. `vs` feeds the outputs and `vcc` the logic. The low side of both half bridges returns through `sense`, on `gnd` when the chip has no such pin. A chip with no standby input puts `standby` on the net of `enable`, which it then loads once.

`control` is one of two tables. An open output is `off`.

| `control` | `enable` | `standby` | `in1`, `in2` | `out1`, `out2` |
| --- | --- | --- | --- | --- |
| `half_bridges` | high | high | any | each follows its own input |
| `half_bridges` | either low | either low | any | off, off |
| `in_in_pwm` | high | high | high, low | high, low |
| `in_in_pwm` | high | high | low, high | low, high |
| `in_in_pwm` | any | high | high, high | low, low, a short brake |
| `in_in_pwm` | low | high | one or both high | low, low, a short brake |
| `in_in_pwm` | any | high | low, low | off, off |
| `in_in_pwm` | any | low | any | off, off |

`half_bridges` is the L298 (ST DS0218) and the L293D (TI SLRS008D). `in_in_pwm` is the TB6612FNG (Toshiba, 2007-06-30), whose PWM input is `enable`.

| Field | Unit | Rule |
| --- | --- | --- |
| `source`, `sink` | | the stage from `vs` to an output, and from an output to `sense` |
| `source.drop`, `sink.drop` | `V` | greater than 0, optional |
| `source.resistance`, `sink.resistance` | `ohm` | greater than 0 |
| `clamps.drop`, `clamps.resistance` | `V`, `ohm` | greater than 0. `clamps` is optional, the chip's own diodes |
| `input_threshold` | `V` or `1` | `low` and `high`, each with its `typical`, in volts over `gnd` or in shares of `vcc` |
| `input_resistance` | `ohm` | greater than 0, from each input to `gnd`, or to `vcc` with `open_input` `high` |
| `open_input` | | `low` or `high`, optional, what an input with no wire reads by the sheet |
| `input_delays`, `enable_delays` | `ps` | `source_on`, `source_off`, `sink_on` and `sink_off` of each |
| `vs`, `vcc` | | the levels and the draw of each supply |
| `min`, `release`, `max` | `V` | greater than 0, with `release` at most `min` and `max` optional |
| `off_current`, `low_current`, `high_current` | `A` | at least 0 |

A stage with a `drop` is bipolar. It passes current one way, `(v - drop) / resistance` once past a knee 50 mV wide, and nothing back. A stage without one is a MOSFET's channel, a resistance both ways. Each clamp follows the bipolar law, from an output to `vs` and from `sense` to an output, whether the stage beside it is on or off. A stage that is off passes nothing.

`open_input` is `low` on a chip with pull-downs, such as the TB6612FNG with its 200 kohm. That joins each input to `gnd` for [`net.floating`](diagnostics.md#netfloating), so an input left open warns of nothing. It is `high` on a chip whose input current runs out of the pin, such as the L293D, and left out when the sheet does not say, such as the L298's. An open input of either warns `net.floating`. It reads high on the first and low on the second.

Each stage turns after its own delay, to the picosecond. The delays count from the input that moved, `enable_delays` when that is `enable` or `standby` or a supply came up. An input that comes back before a delay ends leaves that stage as it was. A stage does not turn on before the other one of its half bridge is off, so the two never short the supply.

The bridge drives its outputs once `vs` and `vcc` are both at their `min`, and lets go of them at once when either falls to its `release`. Between the two it drives on, and `rating.supply_low` warns. Each supply gives `off_current` while both outputs are off, and `low_current` or `high_current` for each half bridge by its output's level. A bridge that is not powered draws as a resistance of `off_current` at `min` would. A supply that carries the bridge off and not on leaves it off until the next step.

`ratings` is optional, and so is each key. `output_current` bounds the current through `out1` and through `out2`, and `power` bounds `#<part>.p`, the heat in the bridge. `vs_voltage`, `vcc_voltage`, `input_voltage` and `sense_voltage` are the most each pin takes over `gnd`. `input_below_gnd` and `sense_below_gnd` are how far those pins may sit under it, and `output_margin` how far an output may pass `vs` or `gnd`. `max` of a supply is the top of its operating range.

A bridge's only quantity is `p`, and its logic signals are `enable`, `in1`, `in2` and `standby`. It leaves out the slopes of its edges, the die's temperature with its thermal shutdown, and a current limit.

The six `packages/engine/tests/circuits/h-bridge-*` examples run an RF-300FA motor forward, brake or let it coast, and reverse it, on an L298, an L293D and a TB6612FNG at 490 Hz and at 20 kHz. All match ngspice.

### Diode and LED

`kind` is `diode` or `led`. Both take the same fields and solve the same equation. Pins are `anode` and `cathode`.

The part is a junction in series with a resistance. The junction current is `Is * (exp(vj / (N * kT/q)) - 1) + GMIN * vj` down to `vj = -3 * N * kT/q`. Below that it is `-Is * (1 + (3 * N * kT/q / (e * vj))^3) + GMIN * vj`, ngspice-42's reverse law with no breakdown voltage. The two meet at `-3 * N * kT/q` in current and slope. `GMIN` is 1e-12 S across the junction, from the internal node to the cathode, where ngspice-42 puts `CKTgmin`. The engine puts no node gmin on that internal node. `V(anode) - V(cathode)` is `vj` plus the current times `Rs`.

| Field | Symbol | Unit |
| --- | --- | --- |
| `saturation_current` | `Is` | `A` |
| `emission_coefficient` | `N` | `1` |
| `series_resistance` | `Rs` | `ohm` |

Each value must be greater than 0, and its reciprocal must be finite. Those are the resistor's rules. `n*VT` must also be a normal number, and `vcrit` must be finite and positive. `VT` is `k*T/q` at 298.15 K with the exact SI values of `k` and `q`. `vcrit` is `n*VT*ln(n*VT/(sqrt(2)*Is))`, which is positive when `n*VT > sqrt(2)*Is`. A junction that breaks either condition is `netlist.value` with rule `finite_junction`. The field is `emission_coefficient` when `n*VT` is not normal. It is also `emission_coefficient` when `vcrit` is not finite and positive and `Is` is a normal number. The field is `saturation_current` when `vcrit` is not finite and positive and `Is` is not a normal number.

The device is at 25 C, 298.15 K. `k` and `q` are the exact SI values. There is no temperature field and no temperature scaling. A value fitted at another temperature does not describe the part here.

`ratings` holds `current` and `power`, plus an optional `reverse_voltage` in `V`: how far `V(anode) - V(cathode)` may sit below 0 before `#<part>.v` warns [`rating.voltage`](diagnostics.md#ratingvoltage). Omitting `reverse_voltage` or setting it to `null` leaves reverse voltage unrated.

`packages/engine/tests/circuits/led-5v` and `packages/engine/tests/circuits/led-9v` use a Kingbright WP7113ID, a red 5 mm LED. Its `Is`, `N`, and `Rs` solve the equation exactly through three points read off the datasheet's forward current figure at 25 C: (1.70 V, 2 mA), (1.90 V, 10 mA), and (2.00 V, 20 mA). The fit gives `Is` = 6.711e-10 A, `N` = 4.427, and `Rs` = 2.115 ohm. Each value's `at` names the figure, the points, and the temperature, so the fit can be redone from the citation.

### Zener

`kind` is `zener`. Pins are `anode` and `cathode`.

The part is two junctions. `series_resistance` joins the anode to internal node 0, and the forward junction runs from there to the cathode, with the diode's law and the forward `Is` and `N`. `breakdown_resistance` joins internal node 1 to the cathode, and the breakdown junction runs from internal node 1 to internal node 0. Breakdown current does not flow in the forward junction. Each junction has its own `GMIN`, 1e-12 S, across it. The engine puts no node gmin on either internal node. `i` is the current through `series_resistance`, entering the anode. In breakdown `i` and `v` are negative.

| Field | Symbol | Unit |
| --- | --- | --- |
| `saturation_current` | `Is` | `A` |
| `emission_coefficient` | `N` | `1` |
| `series_resistance` | `Rs` | `ohm` |
| `zener_voltage` | `VZ` | `V` |
| `zener_current` | `IZT` | `A` |
| `zener_impedance` | `ZZT` | `ohm` |
| `breakdown_resistance` | `Rb` | `ohm` |

`VZ` is the pin voltage at `IZT` in breakdown. `ZZT` is the slope of that pin voltage at `IZT`. A datasheet column headed at 1 kHz is used here as the DC slope. Each of the seven values must be greater than 0, and its reciprocal must be finite. `zener_impedance` must exceed `series_resistance + breakdown_resistance`. Less or equal is `netlist.value` with rule `above_resistance` on `zener_impedance`. `zener_voltage` must exceed `zener_current * (series_resistance + breakdown_resistance)`. Less or equal is `netlist.value` with rule `above_drop` on `zener_voltage`. When either inequality fails, the part does not also report `finite_junction`.

When both hold, the engine derives the breakdown junction:

```text
nbvt = (ZZT - Rs - Rb) * IZT
bvj  = VZ - IZT * (Rs + Rb)
Isb  = IZT / expm1(bvj / nbvt)
```

`expm1` comes from `libm`. At `IZT` the pin voltage is `VZ`. The slope there is `Rs + Rb + nbvt / (IZT + Isb)`, which equals `ZZT` when `Isb` is negligible beside `IZT`. `nbvt` must be normal. `Isb` must be normal and positive, and the breakdown junction's `vcrit` must be finite and positive. A break is `finite_junction`. It names `zener_impedance` when `nbvt` is not normal, and `zener_voltage` when `Isb` or `vcrit` is not. The forward junction follows the diode's `finite_junction` rule on its own fields.

The device is at 25 C, 298.15 K. There is no temperature field, no `VZ` temperature coefficient, and no junction capacitance. A thermal-equilibrium reading taken at another temperature does not describe the part here.

`ratings` holds `current` and `power`. `current` bounds `|i|` in both directions. That is stricter than a sheet that states a forward drop at a current above the reverse current limit.

`packages/engine/scripts/fit_zener.py` fits the 1N4733A row. `Is`, `N` and `Rs` solve the forward equation through three stroke centers of Vishay 85816 Rev. 2.7, p3 Fig. 2, at Tj = 25 C: (0.622 V, 0.1 mA), (0.695 V, 1 mA), and (0.876 V, 100 mA). `VZ`, `IZT` and `ZZT` are that document's p2 row, 5.1 V, 49 mA and 7 ohm. `Rb` is the value that puts 1 mA on the 4.46 V read of EIC 1N4727A to 1N4761A Fig. 1 at TA = 25 C. The script prints `Is` = 2.908000103814407e-13 A, `N` = 1.2314970051462708, `Rs` = 0.35129980768421137 ohm and `Rb` = 4.5183447909672836 ohm. The forward drop at 200 mA is 0.932671 V, under the 1.2 V maximum. The slope at 49 mA is 7 ohm. Against the figure, the model is 4.460 V at 1 mA, 4.6475 V at 5 mA (1.695% high), 4.7442 V at 10 mA (1.807% high) and 5.100 V at 49 mA (0.394% above the 5.08 V read). The impedance at 1 mA is 109.2571 ohm, under the 550 ohm maximum. At 1 V reverse the current entering the anode is -2.2907918471752469e-12 A. The total includes both junctions and `GMIN`, and the reverse-current maximum is 10 uA. The reverse curve below 1 mA is an extrapolation, since no point under 1 mA was fit. Current in a circuit biased below the knee is likely under-predicted. The examples are the 5.1 V part.

`packages/engine/tests/circuits/zener-shunt` is 9 V through 100 ohm into the zener, with a 1 kohm load. The cathode sits at 4.996963715824736 V and the zener current is -0.03503339912093094 A. `packages/engine/tests/circuits/zener-sweep` steps a pin from -2 V to 12 V in 0.25 V levels, one per millisecond, through 220 ohm into the cathode, and accepts 190 steps after t = 0. The rows pass through forward, reverse below the knee, the knee and breakdown.

### Linear regulator

`kind` is `linear_regulator`. Pins are `in`, `out` and `gnd`.

The part is one branch. `i` is the pass current from `in` to `out`. `vi` is `V(in) - V(gnd)` and `vo` is `V(out) - V(gnd)`.

```text
vset = Vout + k * (vi - Vout)
a    = vset - Ro * i
raw  = vi - Vdo - Rdo * i
f    = -s * un(-vi / s) - Rf * i
b    = f + s * sp((raw - f) / s)
vo   = smin(a, b) - Rlim * d * sp((i - Ilim) / d) + Rblk * db * sp(-i / db)
ig   = (Iq + r * i) * h(vi / Vdo) + Iq * (vi / Vdo) * h(-vi / Vdo)
```

`sp(x)` is `ln(1 + e^x)`, written as `x + ln(1 + e^-x)` when `x` is positive, so the exponential's argument stays at or below 0. `smin(a, b)` is `a - s * sp((a - b) / s)`. `b` is that same smooth maximum of `raw` and `f`. `un(x)` is 0 at and below 0, `x^3 - x^4 / 2` from 0 to 1, and `x - 1/2` above that, so the output's floor is the ground pin, or the input where that is lower. The pass element only takes current from `in`, so nothing holds `out` over an input that sits below ground. `h(x)` is 0 at and below 0, `3x^2 - 2x^3` from 0 to 1, and 1 at and above 1. `ln` and `exp` come from `libm`. The second term of `ig` is 0 for `vi` at least 0, derivative included, so a circuit whose input stays up is unchanged. Below 0 it loads the input. It is `-Iq` at `vi` = `-Vdo`, and `Iq * vi / Vdo` further below. That current leaves pin `in`, so a series diode's leakage holds a reversed input near 0 V instead of letting the leak set the pin to the source.

`s` is 1e-3 V, the width of the smooth maximum and of the dropout knee. `Rf` is 0.25 ohm. `db/di` stays between `-Rf` and `-Rdo`, and `db/dvi` stays between 0 and 1. Below the floor the softplus of `raw` alone underflows to 0, and the floor keeps a slope of `-Rf`. With the input at the ground pin and no load, `b` is 0. A load that draws pass current `i` then sits near `-Rf * i`, which is below the pin. A current source of 0.5 A from `out` to `gnd`, with the input held at 0 V, solves at -0.12499999999996891 V. A 10 us trapezoidal run of `packages/engine/tests/circuits/regulator-load-step` stops when the floor is 0.15 ohm, at 1.21482e-09 s on `vx_u1#branch`, and finishes when the floor is 0.2 ohm. A floor of 0.25 ohm finishes that run, the same deck with 100 uF on the output, the same deck stepping the input to 4 V, and the same deck with a 1 ohm dropout resistance. `d` is `1e-3 * Ilim`. `Rlim` is `100 * Vout / Ilim`, so a short sits about 1% above `Ilim`. `Rblk` is 1e9 ohm and `db` is 1e-12 A, so a reverse current stays under a nanoamp per volt. These numbers are constants of the law. They are not fields.

`iin` is `i + ig - id`, the current entering `in`. `iout` is `id - i`, the current entering `out`. `id` is the current of `reverse_diode`, 0 for a part without one. The ground pin takes `-ig`. `p` is `vi * iin + vo * iout`.

The stamp reads the last solution, because the row is the law linearised at that current and that `vi`. The first linearisation, from a zero start, is not the operating point, and the solve iterates on it. The part has no junction, so it takes no `pnjlim` and no limiting. Convergence compares the solved `vo` with the law at the solved `i` and `vi`.

`in` joins `gnd`, and `out` joins `gnd`. Both are DC paths. A capacitor on the input and a capacitor on the output, with nothing else, are not `net.floating`.

| Field | Symbol | Unit |
| --- | --- | --- |
| `output_voltage` | `Vout` | `V` |
| `line_regulation` | `k` | `1` |
| `output_resistance` | `Ro` | `ohm` |
| `dropout_voltage` | `Vdo` | `V` |
| `dropout_resistance` | `Rdo` | `ohm` |
| `current_limit` | `Ilim` | `A` |
| `quiescent_current` | `Iq` | `A` |
| `ground_current_ratio` | `r` | `1` |
| `reverse_diode` | | optional, an object |

`reverse_diode` is the diode many real regulators have from `out` to `in`, such as the pass transistor's own. It holds `saturation_current`, `emission_coefficient` and `series_resistance`, with the units, rules and law of a [diode](#diode-and-led) whose anode is `out` and whose cathode is `in`. Its current `id` adds to `iout` and leaves `iin`, so `p` holds its heat. Where a rail feeds `out` and nothing feeds `in`, the input sits one diode drop under the output and carries `ig` and whatever the input feeds. A part leaves it out when its sheet shows no such path, and the input then takes no current from the output. The catalog's AMS1117, LM7805, LP2985, SGM6029C and XC6206 have it. The SGM2212's sheet draws two diodes back to back, which block both ways.

`output_voltage`, `output_resistance`, `dropout_voltage`, `dropout_resistance` and `current_limit` must be greater than 0, and each reciprocal must be finite. `line_regulation` must be at least 0 and below 1. A value outside that is `netlist.value` with rule `below_one`. `quiescent_current` and `ground_current_ratio` must be at least 0. A negative value is `netlist.value` with rule `non_negative`.

`ratings` holds `current` and `power`, and may hold `input_voltage`, `input_max` and `reverse_voltage`, in `V`. `current` bounds the current the output gives. `power` judges current back in by its heat. `reverse_voltage` is the most `V(out) - V(in)` may be, 0.3 V on the LP2985 and XC6206 sheets. Past it for 1 ms, pin `out` warns [`rating.voltage`](diagnostics.md#ratingvoltage), but only while a source's current, more than 1 uA of it, reaches `out` by a way that does not pass `in` and crosses only resistors under 1 kohm. So a supply behind an open contact, or a transistor that is off, does not count until it is on. A module that is off sits past the limit too, at 0.5 V, when its pull-ups push a harmless fraction of a milliamp back, and it stays quiet. `input_voltage` is the most `V(in) - V(gnd)` may be. Past it, pin `in` warns [`rating.voltage`](diagnostics.md#ratingvoltage). It must be greater than 0, else `netlist.value` with rule `positive` on `ratings.input_voltage`. An absent key or `null` rates no ceiling. `input_max` is the top of the input's operating range, and an input between it and `input_voltage` warns `rating.voltage` as a margin case. The catalog's regulators carry their sheets' absolute maxima: LM7805 35 V, AMS1117 15 V, SGM2212 22 V and LP2985 16 V.

The law is the DC table. It has no internal pole and no output inductance. It has no enable pin. Pin `in` warns [`rating.supply_reversed`](diagnostics.md#ratingsupply_reversed) below -0.3 V over `gnd`. LP2985, TI SLVS522, states that floor. The AMS1117 sheet this repo cites states a 15 V maximum and no negative floor, and the SGM2212 sheet states 22 V and no negative floor, so -0.3 V is the model's floor for every `linear_regulator`, the margin a chip pin uses below its ground. A pin exactly on -0.3 V is inside. Pin `out` warns [`regulator.current_limit`](diagnostics.md#regulatorcurrent_limit) when a load holds the pass current at `current_limit` and pulls the output below its regulation target, outside brief power-on capacitor charging. Current flows from `out` back to `in` only through `reverse_diode`. The current limit is flat. There is no thermal shutdown, and a `power` rating warns instead. `ig` follows `h` while `vi` is positive and the reverse term while `vi` is negative, and it does not add a further rise in dropout. There is no minimum load. Ripple from the input reaches the output through the static `k`.

`packages/engine/scripts/fit_regulator.py` fits the LM1117-3.3 row of TI LM1117, SNOS412Q. `output_voltage` is 3.3 V, the p5 typical at 10 mA and VIN 5 V. `line_regulation` is `0.001 / 10.25` = 9.75609756097561e-05, the p5 typical of 1 mV from 4.75 V to 15 V at 0 mA. `output_resistance` is `0.001 / 0.8` = 0.00125 ohm, the p5 typical of 1 mV from 0 to 800 mA at VIN 4.75 V. `dropout_resistance` is `0.1 / 0.7` = 0.14285714285714288 ohm and `dropout_voltage` is 1.0857142857142859 V, the line through the p6 typicals of 1.10 V at 100 mA and 1.20 V at 800 mA. `current_limit` is 1.2 A, the p6 typical at a 5 V differential. `quiescent_current` is 0.005 A, the p6 LM1117-3.3 typical. The maximum on that row is 10 mA, at VIN of at most 15 V, and the model uses the typical. `ground_current_ratio` is 0. The p6 table gives no load term, and the model holds the ground current at 5 mA wherever `h` is 1. `ratings.current` is 0.8 A, the p1 output current, which is also the top of the p5 load-regulation range from 0 to 800 mA. `ratings.power` is `(125 - 25) / 61.6` = 1.6233766233766234 W. Section 7.3's recommended junction limit is 125 C and section 7.4's SOT-223 RθJA is 61.6 C/W. The ambient in that figure is 25 C. Section 7.1's absolute junction limit is 150 C, which would be 2.029220779220779 W. The rating uses 125 C.

Note 3 on p5 measures line and load regulation at constant junction room temperature. The fit uses that table. Figure 7-1 at 25 C reads about 1.0 V at no load and about 1.17 V at 800 mA. Figure 7-3 reads about -0.2% for an 800 mA step at 25 C, which is 6.6 mV at 3.3 V. The figures do not name the version.

The script's law, with the output's gmin carrying the no-load current, gives 3.3001533536585366 V at 10 mA and 5 V, inside the p5 window of 3.267 V to 3.333 V. Line regulation from 4.75 V to 15 V is 0.0009999644533134067 V. Load regulation from no load to 800 mA at 4.75 V is 0.0010362129392489372 V, 36 uV over the 1 mV typical, inside 0.1 mV. From 100 mA to 800 mA it is 0.0008749999999997371 V. Dropout by note 4, a 100 mV drop from the value at 4.8 V, is 1.1 V at 100 mA, 1.1571428571428575 V at 500 mA and 1.2000000000000002 V at 800 mA. The 500 mA point is the one the line does not use. The table says 1.15 V, so the model is 0.007142857142857562 V high. A short at a 5 V differential draws 1.2119950393315033 A, inside the p6 window of 0.8 A to 1.5 A. The ground current at 5 V is 0.005 A.

Figure 7-8 is captioned for the LM1117-5.0. It prints CIN and COUT of 10 uF tantalum, VIN of 6.5 V, a 0.1 A preload, and a step from 0.1 A to 0.5 A. The dip read from that figure for the ratio is 0.14 V. This model's 0.5 A step on 10 uF moves the output by `Ro` times the step, 0.000625 V. The ratio of that reading to the model's step is 224.00000000000003, and 280.0 per ampere. The gap is 2.35 orders of magnitude. The 0.14 V depth, the recovery, and an inductance read off that dip are readings of the 5.0 V figure.

The AMS1117 states dropout at a 1% drop. At 3.3 V that is 33 mV. SNOS412Q note 4 is a 100 mV drop. The two 1.1 V numbers are different measurements. This fit uses the 100 mV definition, and it does not fit the AMS1117.

`packages/engine/tests/circuits/regulator-3v3` is 5 V into 33 ohm. The output sits at 3.300040852111104 V, `#u1.iout` is -0.10000123794606076 A and `#u1.iin` is 0.10500123794606077 A. `packages/engine/tests/circuits/regulator-dropout` steps the input from 0 V to 6 V in 0.1 V levels, one per millisecond, into 33 ohm. The rows pass through off, dropout, the knee and regulation. At 12 ms the input is 1.1 V and `#net.vout` is 0.014224138525133514 V, which is 5.798777846788283e-10 V above the unfloored reference 0.01422413794525573 V. At 13 ms the input is 1.2 V and `#net.vout` is 0.11379310344825949 V, which is 1.421500417375654e-11 V below the unfloored reference 0.1137931034624745 V. `packages/engine/tests/circuits/regulator-load-step` steps 5 V on at 1 ns, with 10 uF on the output, a 330 ohm preload, and a switch that adds 6.6 ohm from 1 ms to 3 ms. It accepts 226 steps after t = 0. The same capacitor, preload and switch, fed by an ideal 3.3 V source that is already at 3.3 V, accepts 68. The charge from 0 to 40 us takes 89 of the 226, and the window from 28 us to 40 us takes 5. The 100 us after the two load edges take 84 together. Two steps last 1 ns. Between 40 us and the first load edge `#net.vout` does not reverse. Ten times `output_resistance` accepts 310 steps, and a tenth accepts 189. The charge current is about 1.21 A, so the run warns `rating.current` and `rating.power`. The fixture `regulator-c100u` is that circuit with 100 uF on the output and the load step's `grid_ps` of 10 us. `regulator-step-4v` is that circuit with the input stepping to 4 V and `grid_ps` of 20 us. `regulator-rdo-1` is that circuit with `dropout_resistance` of 1 ohm, `dropout_voltage` of 0.1 V and `grid_ps` of 10 us. Their references use the same trapezoidal options as the load step.

The board fragment uses a second fit of the same law, the legacy standard-grade LP2985-33 of TI SLVS522S. Page 30 Table 8-1 allows that orderable part to be the legacy chip or the new chip. The fit uses the legacy column because the revision 3 schematic predates the new chip. `packages/engine/scripts/fit_regulator.py lp2985` computes it. The floor constants are the ones above. `output_voltage` is 3.3 V, page 30 Table 8-1, where orderable code 33 means 3.3 V. `line_regulation` is 0.000231, from the page 5 legacy typical of 0.007 %/V over the 11.7 V from 4.3 V to 16.0 V, times 3.3 V. `output_resistance` is 0.3322147651006711 ohm. The page 5 standard-grade window widens by 0.049499999999999995 V from 0.001 A to 0.15 A, and 0.149 A is that span. The printed tolerances are 0.015 and 0.03. That window runs to the rated output current, so the fit uses this slope. The same reading of the 1 mA to 50 mA window, tolerances 0.015 and 0.025 from 0.001 A to 0.050 A, is 0.673469387755102 ohm. Page 25 Figure 7-3 reads about 0.26 ohm and Figure 7-5 reads about 0.29 ohm. Those figures are legacy load steps. This field is the 150 mA window's slope. A typical-part reading would come from the figures. `dropout_resistance` is 1.8322147651006713 ohm and `dropout_voltage` is 0.0051677852348993285 V, the line through the page 6 legacy typicals of 0.007 V at 0.001 A and 0.28 V at 0.15 A. `current_limit` is 0.35 A, the page 7 legacy peak typical. `quiescent_current` is 6.5e-05 A, the page 6 legacy typical at 0 A. `ground_current_ratio` is 0.005233333333333334, through 6.5e-05 A at 0 A and 0.00085 A at 0.15 A. `ratings.current` is 0.15 A, the p4 section 5.3 maximum. `ratings.power` is 0.48685491723466406 W, `(125.0 - 25.0) / 205.4`. Section 5.3's recommended junction limit is 125.0 C and section 5.4's legacy DBV RθJA is 205.4 C/W. The absolute junction limit of 150.0 C would be 0.6085686465433301 W. The rating uses 125.0 C.

At 0.001 A and 4.3 V the law gives 3.299898785234899 V, inside 3.2504999999999997 V to 3.3494999999999995 V. Unloaded line regulation from 4.3 V to 16.0 V is 0.002702604015081711 V, against 0.0027026999999999997 V. Load regulation from 0.001 A to 0.15 A at 4.3 V is 0.0495000000000001 V. Dropout by note 1 on page 7 is 0.007000000000000117 V at 0.001 A and 0.28000000000000025 V at 0.15 A. The points the line does not use are 0.004474638054340119 V at 0 A against 0.001 V, 0.023489932885906395 V at 0.01 A against 0.04 V, and 0.09677852348993321 V at 0.05 A against 0.12 V. A short at 5 V draws 0.3533758822109669 A. The page 7 legacy short typical is 0.4 A, and the law's headroom cannot match it. Ground current at 5 V is 6.5e-05 A at 0 A and 0.00085 A at 0.15 A. It is 7.023333333333332e-05 A at 0.001 A against 7.5e-05 A, 0.00011733333333333333 A at 0.01 A against 0.00012 A, and 0.00032666666666666673 A at 0.05 A against 0.00035 A. An open output at 5 V sits at 3.3004289040043036 V. An open output at 0 V sits at 0.0006984790072844244 V.

The law cannot match the page 7 legacy ripple rejection of 45 dB at 1000 Hz, the output noise of 30 uVrms, or the shutdown ground current of 0.01 uA. The ON/OFF high typical is 1.4 V. The board ties that pin to the input, and the model has no enable. The legacy minimum output capacitor is 2.2 uF. The schematic's C3 is 1 uF. The law has no stability condition. Section 7.1.4 on page 21 allows the output 0.3 V above the input, which `ratings.reverse_voltage` holds it to. Reverse current in the body diode is not limited, and the catalog's part passes it through `reverse_diode`. The ground-current ramp reaches its full value at `dropout_voltage`, 0.0051677852348993285 V. The legacy chip is specified from 2.2 V. The new chip's UVLO, 2.2 V typical and 2.4 V maximum rising, is not modelled, and the legacy column has none.

### Analog temperature sensor

`kind` is `analog_temp_sensor`. Pins are `vs`, `vout` and `gnd`.

Its open-circuit output voltage follows `output_voltage` (a fixed value in `V` or a world-driven curve such as `linear` over `temperature`), smoothly clamped between `0` and `V(vs) - V(gnd)` and gated by a smooth supply ramp from the `0.1 V` unpowered floor to `0.3 V`, in series with `output_resistance` (a fixed value in `ohm` or a world-driven curve such as `step` over `temperature`). While powered it draws `quiescent_current` from `vs` to `gnd`, plus any current sourced out of `vout`; current sunk into `vout` returns to `gnd`. When unpowered (`V(vs) - V(gnd) <= 0.1 V`), the output sits at `0 V` over `gnd` and the supply draws nothing. `vs` and `vout` each have a DC path to `gnd`. Its observed quantities are `iin` (entering `vs`), `iout` (entering `vout`), and `p`.

| Field | Unit | Rule |
| --- | --- | --- |
| `output_voltage` | `V` | value or world curve, finite over range |
| `output_resistance` | `ohm` | value or world curve, positive with finite reciprocal over range |
| `quiescent_current` | `A` | non-negative |

`ratings` is optional. When present it may hold `supply_min` and `supply_max`, the operating supply range as positive values in `V` with `supply_min < supply_max`, and `supply_voltage`, a positive value in `V` (absolute maximum `V(vs) - V(gnd)` ceiling). A powered supply below `supply_min` keeps working (clamped to `vs`) and warns [`rating.supply_low`](diagnostics.md#ratingsupply_low), with the same unpowered floor and power-cycle rules as every chip's minimum. A supply above `supply_max` keeps working and warns [`rating.voltage`](diagnostics.md#ratingvoltage). Exceeding `supply_voltage` keeps working and warns [`rating.voltage`](diagnostics.md#ratingvoltage) past the ceiling.

### Op-amp

`kind` is `op_amp`. Pins are `in_p`, `in_n`, `out`, `vcc` and `gnd`. One part is one channel. A dual part, such as `parts/lmv358-msop8` or `parts/lm358-dip8`, maps two bodies, `a` and `b`, onto the same `vcc` and `gnd`.

The part is a behavioural element with one pole. It has one internal node, the integrator `x`, with a capacitor `C` of 1 nF from `x` to `gnd`, and two branches. Branch 0 is that capacitor's current. Branch 1 is the output current `i`, which leaves the part at `out`, so `i` is positive while the part sources. `vd` is `V(in_p) - V(in_n)`, `u` is `V(x) - V(gnd)`, `s` is `V(vcc) - V(gnd)` and `vo` is `V(out) - V(gnd)`. `sp` and `ln` are as in [Linear regulator](#linear-regulator), and `sg(x)` is `1 / (1 + e^-x)`.

```text
C du/dt = Is * tanh(gm * vd / Is) - (u - s/2) / R - G * kc * (sp((u - s - 0.1) / kc) - sp((-0.1 - u) / kc))
Is      = SR * C
gm      = 2 * pi * GBW * C
R       = A0 / gm
t       = lo + k * sp((u - lo) / k) - k * sp((u - hi) / k),   lo = Vsl,  hi = s - Vsh
vo      = t - Ro * i - Rl * d * sp((i - Isc) / d) + Rl * d * sp((-i - Isc) / d)
```

The integrator slews at `SR` while `|vd|` is large, and its unity-gain frequency is `GBW`, because `gm / (2 * pi * C)` is `GBW`. `R` to mid-supply sets the DC gain to `A0`. `C` cancels from every answer. `G` is `1e7 * C` siemens and `kc` is 0.01 V, a soft clamp that holds `u` within about 0.1 V of each rail. While the slew current runs into the clamp, `u` sits `0.1 + kc * ln(exp(SR / 1e5 V/s) - 1)` past the rail, 0.2 V at 1 V/us. `k` is 1e-3 V, the knee of the swing. `d` is `1e-3 * Isc` and `Rl` is `500 V / Isc`, so a short sits a little past `Isc`.

The output current is drawn from `vcc` when the part sources and returned to `gnd` when it sinks: `vcc` gives `i * sg(i / 1 uA)` and `gnd` gives the rest. A bias current of `Ib * sg((V(vcc) - 0.8 - V(input)) / 0.05)` leaves each input, drawn from `vcc`, so it turns off as the input comes within 0.8 V of `vcc`. That 0.8 V is a constant of the law. It is the LMV358's typical point where the bias current turns off, and it is not `input_headroom`. A conductance of `Icc / 5 V` joins `vcc` to `gnd`, so the supply current is `Icc` at a 5 V supply and scales with it. Every current enters and leaves at a pin. These numbers are constants of the law. They are not fields.

The stamp reads the last solution, as the regulator's does. Each input's bias current is linearised at a limited headroom, as a junction is, because it falls by `e` each 0.05 V. Convergence compares the solved `vo` with the law at the solved `u`, `s` and `i`. The internal node takes no node gmin.

`out` joins `vcc` and `gnd`, and `vcc` joins `gnd`. These are DC paths. An input is not: a net reached only through an input is `net.floating`.

`open_collector` is optional and `false` by default. At `true` the output only sinks, as a comparator's does, and the output row becomes:

```text
q * vo = -Ro * i - Rl * d * sp((i - Isc) / d) + Rl * d * sp((-i - Isc) / d)
q      = sg((s/2 - u) / 0.05) * sg((s - 1) / 0.05)
```

`q` is how far the output is on. With `in_n` the higher input it is 1, and `out` sits at the voltage the sunk current makes across `Ro`. With `in_p` the higher one it is 0, no current flows, and `out` goes where its pull-up takes it, which may be over `vcc`. Under a 1 V supply the output stays off. `swing_high` and `swing_low` are still required and are not read. `out` joins only `gnd`, so without a pull-up nothing holds its net while the output is off. `parts/lm393-soic8` is two such parts.

| Field | Symbol | Unit |
| --- | --- | --- |
| `gain_bandwidth` | `GBW` | `Hz` |
| `slew_rate` | `SR` | `V/s` |
| `open_loop_gain` | `A0` | `1` |
| `input_bias_current` | `Ib` | `A` |
| `swing_high` | `Vsh` | `V` |
| `swing_low` | `Vsl` | `V` |
| `output_resistance` | `Ro` | `ohm` |
| `short_circuit_current` | `Isc` | `A` |
| `supply_current` | `Icc` | `A` |
| `input_headroom` | none | `V` |

`differential_resistance` and `common_mode_resistance` are optional, in `ohm` and greater than 0. The first joins `in_p` and `in_n`, and the second joins each of them to `gnd`. They hold an input that nothing drives, whose bias current would otherwise carry it. They are not DC paths, so such an input is still `net.floating`. A part whose sheet gives none leaves them out.

`gain_bandwidth`, `slew_rate`, `open_loop_gain`, `output_resistance` and `short_circuit_current` must be greater than 0, and each reciprocal must be finite. Zero or a negative value is `netlist.value` with rule `positive`. At exactly 0 ohm the output row has no current slope below the limit, so Newton's matrix is singular when another source fixes the output. Any positive resistance gives that row a slope. `input_bias_current`, `swing_high`, `swing_low`, `supply_current` and `input_headroom` must be at least 0. A negative value is `netlist.value` with rule `non_negative`.

`inputs_in_range` is optional and says how many inputs the output needs inside the input range: `both`, the default, or `one`, for a part whose sheet keeps the output correct while one input is inside.

An op-amp has no quantities. Its `ratings` object is optional, and each of its keys is too: `supply_voltage`, the most `V(vcc) - V(gnd)` may be, checked as [`rating.voltage`](diagnostics.md#ratingvoltage) on `vcc`, `input_voltage`, the most `in_p` and `in_n` may each be over `gnd`, and `input_below_gnd`, how far they may sit below it. All are in `V`. `supply_voltage` and `input_voltage` must be greater than 0, and `input_below_gnd` at least 0, else `netlist.value` with rule `positive` or `non_negative` on the dotted field. Two amplifiers that share a supply carry `supply_voltage` on one, so the pin warns once. A positive `input_headroom` is checked as `rating.voltage` too. The ceiling of the input range is `V(vcc) - input_headroom`, measured over the part's `gnd`. With `inputs_in_range` at `both`, each input over it warns. At `one`, only both inputs over it at once warn, in one line that names both, and only while the supply is at least `supply_min`. A pin exactly on the ceiling is inside. Zero rates no ceiling. The differential stage does not read the field, so the pin voltages stay what the law above gives. Read the output current from what the output drives.

Not modelled: input offset voltage, CMRR, PSRR and noise. A second internal pole and the phase margin: the law has one pole, so the part does not peak on its own. `Ro` and a capacitor on the output add a pole outside the part. A follower into 200 pF does not ring, and into 100 nF it rings near 230 kHz. Overdrive recovery past the clamp, and supply current that follows the output current beyond the split above. Temperature. The input stage does not collapse above `input_headroom`: the law keeps comparing, and the run warns. On an LM358, TI SLOS068AB section 7.3.3, page 26, says the output phase is correct while at least one input stays in the common-mode range, and undefined when both inputs are outside it. So `parts/lm358-dip8` sets `inputs_in_range` to `one`. An input below the negative rail is checked through `input_below_gnd`. The law does not change there. One output resistance covers sourcing and sinking alike, so a load returned above ground sees the sourcing slope while sinking.

`packages/engine/tests/circuits/op-amp-*` run the LMV358's electrical values, the typicals of TI SLOS263Y p7 section 6.8 at VCC 5 V, and set `input_headroom` to 0. Zero rates no ceiling, so those runs stay free of `rating.voltage`. The ramp reaches the supply and the step that reverses its current carries the node a little past it. A ceiling at the rail would warn on that step. `parts/lm358-dip8` carries 1.5 V, the SLOS068AB p10 section 5.7 maximum of `(V+) - 1.5 V` for the LM358 at 25 °C, and `parts/lmv358-msop8` carries 0.8 V, which is 5 V minus the section 6.8 typical upper end of 4.2 V. That row's guaranteed upper end is 4 V. `packages/engine/tests/circuit/runs/op_amp.rs` holds each circuit to a band from that table and to the law above. `op-amp-bias` is a follower with `in_p` behind 1 Mohm from 2.5 V, and a second with `in_p` behind 1 Mohm from 4.95 V, where the bias current is off. `op-amp-swing` overdrives four channels into 10 kohm and 2 kohm to 2.5 V. `op-amp-slew` steps a follower from 0.5 V to 4.0 V and back. `op-amp-gain-10k` and `op-amp-gain-200k` drive a gain of 10 with a 64-level staircase of a 10 mV sine. `op-amp-short` holds one output at 0 V and one at 5 V. `op-amp-ramp`, `op-amp-square` and `op-amp-hysteresis` are comparators against 2.5 V, driven by a 500 V/s ramp, a 10 kHz square and the ramp with 10 kohm in and 100 kohm of feedback. `packages/engine/tests/circuit/runs/lm358.rs` runs the same circuits on the values in `parts/lm358-dip8/part.jsonc`, the LM358 column of TI SLOS068AB p10 section 5.7, and returns the swing loads to `gnd`.

### NPN and PNP transistors

`kind` is `npn` or `pnp`. Both take the same fields and solve the same equations. The kind is the polarity. Pins are `collector`, `base` and `emitter`, in SPICE order.

The part is ngspice's Gummel-Poon bipolar transistor at its defaults, which is the transport form of Ebers-Moll with a forward Early voltage. `RB`, `RC` and `RE` join the base, collector and emitter pins to internal nodes `b'`, `c'` and `e'`. The junction voltages are inside them. `vbe = s * (V(b') - V(e'))` and `vbc = s * (V(b') - V(c'))`, where `s` is +1 for `npn` and -1 for `pnp`. `VT` is the diode's.

```text
ibe = IS * (exp(vbe / (NF*VT)) - 1)
ibc = IS * (exp(vbc / (NR*VT)) - 1)
qb  = (1 + sqrt(1 + 4*ibe/IKF)) / 2
ic  = (ibe - ibc) * (1 - vbc/VAF) / qb - ibc/BR - GMIN*vbc
ib  = ibe/BF + ibc/BR + GMIN*(vbe + vbc)
```

`qb` is ngspice-42's high-injection term. With `vbc` at 0 it gives `ic / ib = BF / (1 + ic/IKF)`, so the gain falls above the knee. A part with no `forward_knee_current` has `qb` of 1.

Below `vbe = -3 * NF*VT`, `ibe` is `-IS * (1 + (3 * NF*VT / (e * vbe))^3)` in place of the exponential, and below `vbc = -3 * NR*VT`, `ibc` is `-IS * (1 + (3 * NR*VT / (e * vbc))^3)`. That is the diode's reverse law, which ngspice-42's `bjtload` takes on each junction. `s * ic` enters `c'` and `s * ib` enters `b'`. `GMIN` is 1e-12 S across each junction, where ngspice puts it. `CJE` is a constant capacitance from `b'` to `e'`, and `CJC` one from `b'` to `c'`. The step's error control holds both as it holds a capacitor part.

| Field | Symbol | ngspice | Unit |
| --- | --- | --- | --- |
| `saturation_current` | `IS` | `is` | `A` |
| `forward_beta` | `BF` | `bf` | `1` |
| `reverse_beta` | `BR` | `br` | `1` |
| `forward_emission` | `NF` | `nf` | `1` |
| `reverse_emission` | `NR` | `nr` | `1` |
| `early_voltage` | `VAF` | `vaf` | `V` |
| `base_resistance` | `RB` | `rb` | `ohm` |
| `collector_resistance` | `RC` | `rc` | `ohm` |
| `emitter_resistance` | `RE` | `re` | `ohm` |
| `base_emitter_capacitance` | `CJE` | `cje` with `mje=0` | `F` |
| `base_collector_capacitance` | `CJC` | `cjc` with `mjc=0` | `F` |
| `forward_knee_current`, optional | `IKF` | `ikf` | `A` |

Each value must be greater than 0, and its reciprocal must be finite. Those are the resistor's rules. A PNP takes the same positive values as an NPN. `saturation_current` with `forward_emission`, and `saturation_current` with `reverse_emission`, must each keep the diode's `finite_junction` rule. A pair that breaks it names `forward_emission` or `reverse_emission` where the diode names `emission_coefficient`. When both pairs break it on `saturation_current`, that field is reported once.

`ratings` holds `current` and `power`. `current` bounds `|ic|`.

The model leaves out these effects.

- Beta does not fall at low current, and without `forward_knee_current` it does not fall at high current either. 2N3903/D Rev. 8 Figure 15 shows hFE at 100 mA at about 0.45 of its peak, so a 100 mA switch on a part with no knee needs about twice the base current the model says. A design that saturates with the datasheet's minimum hFE still saturates here. `parts/npn-2n2222-to92` sets `IKF` to 0.57 A, which keeps the typical fall from 150 mA to 500 mA of P2N2222A/D Figure 3's 10 V curve. The figure's 1 V curve falls faster, to about 50 at 500 mA, and one `IKF` cannot hold both, so a real switch above about 300 mA needs more base current than the model says.
- There is no reverse Early voltage. Only reverse-active operation sees it.
- The capacitances do not depend on voltage, and there is no transit time. So a saturated switch has no storage time and turns off early, by up to 200 ns for the 2N3904 row of 2N3903/D and 225 ns for 2N3906/D. At MCU and relay timescales that does not show.
- The device is at 25 C, as the diode is.
- A collector does not break down. Past `VCEO` it conducts nothing more. A b-e junction breaks down 1 V past `ratings.emitter_base_voltage` through 1 ohm, both assumed, and never when the part rates none. The limits between two pins under `ratings` are checked, and a voltage past one warns `rating.voltage`.

The engine's 1e-12 S from every net to ground is not on `c'`, `b'` and `e'`. As in ngspice-42, whose default substrate junction is vertical for an `npn` and lateral for a `pnp`, `GMIN` runs from ground to `c'` in an `npn` and to `b'` in a `pnp`. With the junction `GMIN`, an off NPN with 5 V on its collector takes 10 pA into the collector, as ngspice's does, and an off PNP draws what ngspice's does from its emitter supply.

Eight examples use a small-signal NPN or a small-signal PNP. `packages/engine/tests/circuits/relay-flyback` is one of them. `packages/engine/tests/circuits/npn-led` drives the base from a 5 V pin through 1 kohm and saturates the transistor, which sinks the LED of `packages/engine/tests/circuits/led-5v` through 220 ohm. `packages/engine/tests/circuits/pnp-load` pulls a PNP's base to 0 V through 1 kohm, against a 10 kohm pull-up, and the PNP feeds 100 ohm from 5 V. `packages/engine/tests/circuits/ce-amp` is a common-emitter stage at 12 V, biased by 47 kohm and 10 kohm, with 4.7 kohm on the collector and 1 kohm on the emitter. It sits in the active region, where the Early voltage sets the collector current's slope.

`packages/engine/tests/circuits/npn-sweep` steps a pin from 0 V to 5 V in 50 levels of 0.1 V, one each millisecond, through 4.7 kohm into the base of an NPN with 70 ohm from the collector to 5 V. The collector stays at 5 V in cut-off up to a 0.5 V pin, then falls in a straight line through the active region. From a 2.6 V pin the transistor saturates, and the collector flattens out. More base current no longer moves it, and `ic / ib` falls from 173 to 75. The collector is 0.40 V at 2.7 V and 0.32 V at 5 V.

`packages/engine/tests/circuits/pnp-sweep` steps a pin from 5 V down to 0 V in those 50 levels, through 10 kohm, and the PNP feeds 100 ohm from 5 V. The collector stays near 0 V while the pin is high, then climbs and stops about 0.23 V below the rail. 0.01 ohm sits between the 5 V source and the emitter. It drops under 0.5 mV, and it is there for the ngspice reference, which aborts its first step with the emitter on the ideal source.

`packages/engine/tests/circuits/npn-pulse` drives a 1 kHz pin through 10 kohm into a saturating NPN, with 1 kohm and 100 nF on the collector, and has a row every microsecond. The pin rises at 200 us. The transistor sinks about 74 mA, beta times the base current, so the collector falls in a straight line of about 0.7 V each microsecond, from 5 V at 200 us to 0.22 V at 207 us. The pin falls at 700 us, and 1 kohm charges 100 nF back up, from 10% at 711 us to 90% at 931 us.

`packages/engine/tests/circuits/npn-blinker` is two of those NPNs as an astable. Each collector has 470 ohm and the LED of `packages/engine/tests/circuits/led-5v`. Each base has 47 kohm from 5 V. The 10 uF capacitor runs from the first collector to the second base, and the 4.7 uF capacitor runs from the second collector to the first base. The supply steps from 0 V to 5 V at 1 ns. Both LEDs are off at the first row. Both light for about 9 ms, then take turns. The LED on the first collector stays on for about 271 ms and the LED on the second for about 125 ms, and that pair repeats about every 410 ms. The first turn of the first LED is shorter, about 245 ms. Both LED currents stay above 1 mA for about 4.5 ms at one handoff and about 9.5 ms at the other. The capacitors differ so the on times differ and the first LED leads on every run. With equal capacitors the rounding of the solve chooses which LED leads. `packages/engine/tests/circuit/runs/blinker.rs` reads the on times and the 410 ms from the first collector's falling edges.

The sweeps hold each level for a millisecond, so every row is a settled DC point. They show the DC curve, and the device capacitances carry no current on their rows. `packages/engine/tests/circuits/npn-pulse`, `packages/engine/tests/circuits/npn-blinker`, and the transistor fixtures in [reference.md](reference.md) are the circuits whose rows depend on the capacitances.

The NPN is the 2N3904 row of 2N3903/D Rev. 8, and the PNP is 2N3906/D Rev. 4. `NF` and `NR` are 1. `BF` is 173.2, the geometric mean of the guaranteed hFE of 100 to 300 at 10 mA and 1 V, because the typical gain figure is normalised. `VAF` is 100 V, which puts `hoe` at 9.1 umhos at 1 mA and 10 V, inside both datasheets' ranges. `CJE` and `CJC` are the datasheets' maximum `Cibo` and `Cobo`. `packages/engine/scripts/fit_transistor.py` fits `IS`, `BR`, `RB`, `RC` and `RE` from each datasheet's "ON" voltages figure at 25 C. `BR` comes from `VCE(sat)` at 1 mA, `IS` and `RE` from `VBE` at 1 V at 1 mA and 100 mA, `RB` from `VBE(sat)` at 100 mA, and `RC` from `VCE(sat)` at 100 mA, iterated to a fixed point. It prints the model's voltages at 10 mA and 50 mA beside the readings and the table limits. Each model value is inside the table limits. Figure 15 of 2N3906/D draws 1 to 10 mA narrower than 10 to 100 mA, so the PNP fit reads its points at the labelled 1 mA and 100 mA lines, and its `VBE` at 10 mA is 0.747 V against the curve's 0.728 V. Each value's `at` or `note` names the row or figure and the readings.

```json
{
  "name": "q1",
  "kind": "npn",
  "pins": { "collector": "c", "base": "b", "emitter": "gnd" },
  "saturation_current": { "value": 8.095e-15, "unit": "A" },
  "forward_beta": { "value": 173.2, "unit": "1" },
  "reverse_beta": { "value": 0.2704, "unit": "1" },
  "forward_emission": { "value": 1.0, "unit": "1" },
  "reverse_emission": { "value": 1.0, "unit": "1" },
  "early_voltage": { "value": 100.0, "unit": "V" },
  "base_resistance": { "value": 5.707, "unit": "ohm" },
  "collector_resistance": { "value": 1.531, "unit": "ohm" },
  "emitter_resistance": { "value": 0.867, "unit": "ohm" },
  "base_emitter_capacitance": { "value": 8e-12, "unit": "F" },
  "base_collector_capacitance": { "value": 4e-12, "unit": "F" },
  "ratings": { "current": null, "power": null }
}
```

### N-channel MOSFET

`kind` is `nmos`. Pins are `drain`, `gate` and `source`. The bulk is the source pin.

The part is ngspice's level 1 MOSFET with the bulk on the source, `W/L` folded into `KP`, and a body diode. `vgs` is `V(gate) - V(source)` and `vds` is `V(drain) - V(source)`. For `vds >= 0`:

```text
cutoff     vgs - VTO <= 0     id = 0
saturation vds >= vgs - VTO   id = KP/2 * (vgs - VTO)^2 * (1 + LAMBDA*vds)
linear     otherwise          id = KP * vds * (vgs - VTO - vds/2) * (1 + LAMBDA*vds)
```

For `vds < 0` the drain and source swap roles, so `id = -f(vgs - vds, -vds)`, where `f` is the table above. Below `vds = -VSD` the body diode adds `(vds + VSD) / 0.1 ohm` to `id`, with a parabola over the first 0.05 V. The 0.1 ohm is assumed. The sheets of the catalog's power parts put it between 0.03 and 0.12 ohm. `VSD` is 1 V when the part states none. `GMIN * vds` is then added to `id`. `GMIN` is 1e-12 S. The gate draws no DC current.

`CGS`, `CGD` and `CDS` are constant capacitances from gate to source, gate to drain, and drain to source. The step's error control holds each one as it holds a capacitor part. The part has no internal node.

| Field | Symbol | Unit |
| --- | --- | --- |
| `transconductance_parameter` | `KP` | `A/V^2` |
| `threshold_voltage` | `VTO` | `V` |
| `channel_length_modulation` | `LAMBDA` | `1/V` |
| `gate_source_capacitance` | `CGS` | `F` |
| `gate_drain_capacitance` | `CGD` | `F` |
| `drain_source_capacitance` | `CDS` | `F` |
| `body_diode_forward_voltage` | `VSD` | `V` (optional) |

`transconductance_parameter`, the three capacitances, and `body_diode_forward_voltage` (when present) must be greater than 0, and each reciprocal must be finite. Those are the resistor's rules. `threshold_voltage` must be finite, and it may be negative or zero. `channel_length_modulation` must be at least 0. A wrong unit on it reports `netlist.unit` and does not also report `non_negative`.

`ratings` holds `current` and `power`. `current` bounds `|id|`.

The model leaves out these effects.

- The body diode's recovery. It stops conducting at once.
- Body effect. The bulk is the source pin.
- Series resistance at the drain and the source. The fit folds it into `KP`.
- Subthreshold conduction. Below `VTO` the current is `GMIN * vds`.
- Mobility degradation. The square law fitted at 4 V and 5 V gives 1.86 A at `VGS` = 10 V, where Figure 1 shows about 1.5 A.
- Voltage-dependent capacitances. The gate charge is approximate.

The part has no internal node. The engine's 1e-12 S from every net to ground is on the drain, gate and source nets. The device's own `GMIN` is only from drain to source, which is where ngspice-42 leaves it when `is` is 0 and the bulk is the source. An off device with 5 V from drain to source takes 5 pA into the drain.

`packages/engine/tests/circuits/nmos-led` is a 5 V pin through 100 ohm driving a small-signal N-channel MOSFET that sinks the LED of `packages/engine/tests/circuits/led-5v` and 560 ohm from 12 V. The gate is at 5 V, inside the fit. A 3.3 V gate overstates the drain current. The fit gives 0.115 A at 3.3 V, where Figure 2 reads about 0.07 A. The model conducts from 1.08 V. Figure 2's typical curve starts near 2.5 V. At a 2.5 V gate the model gives about 47 mA, where a typical part passes almost nothing.

`packages/engine/tests/circuits/nmos-sweep` steps a pin from 0 V to 5 V in 50 levels of 0.1 V, through 100 ohm into the gate, with 150 ohm from the drain to 12 V. The drain stays at 12 V below the 1.08 V threshold, the drain current then follows the square law, and the drain voltage falls to about 0.45 V once the MOSFET can sink the load. It is a DC sweep like the BJT ones. The `nmos-pulse` fixture is the circuit whose rows depend on the gate capacitances.

The values are from 2N7000/D Rev. 5. `VTO` is 1.08 V and `KP` is 0.0468 A/V^2. The netlist rounds the two-point solution through Figure 2 at 25 C at (4.0 V, 0.20 A) and (5.0 V, 0.36 A) to those two values. The rounded values give 0.1995 A and 0.3596 A at those gates. `VTO` sits inside the table's 0.8 V to 3.0 V. `LAMBDA` is 0, because Figure 1 draws flat saturation lines. `rDS(on)` at `VGS` = 4.5 V is 6.25 ohm by the model, against the table's 6.0 ohm maximum at 75 mA. `gm` at 200 mA is 0.137 S. The ON CHARACTERISTICS row prints `gfs` as 100 µmhos at `VDS` = 10 V and `ID` = 200 mA. The glyph is a Symbol mu. 2N7000 Rev. C1 states 100 millimhos at those biases, and NDS7002A/D Rev. 11 lists the 2N7000 row as `gFS` minimum 100 mS. Those sheets state 0.1 S. The model is not refit. Its `gm` at 200 mA is above that 0.1 S minimum. `CGD` is the maximum `Crss`, 5 pF. `CGS` is the maximum `Ciss` minus that, 55 pF. `CDS` is the maximum `Coss` minus that, 20 pF. The current rating is 0.2 A and the power rating is 0.35 W, the table's continuous drain current and total dissipation at TC = 25 C.

```json
{
  "name": "m1",
  "kind": "nmos",
  "pins": { "drain": "d", "gate": "g", "source": "gnd" },
  "transconductance_parameter": { "value": 0.0468, "unit": "A/V^2" },
  "threshold_voltage": { "value": 1.08, "unit": "V" },
  "channel_length_modulation": { "value": 0.0, "unit": "1/V" },
  "gate_source_capacitance": { "value": 55e-12, "unit": "F" },
  "gate_drain_capacitance": { "value": 5e-12, "unit": "F" },
  "drain_source_capacitance": { "value": 20e-12, "unit": "F" },
  "ratings": { "current": null, "power": null }
}
```

### P-channel MOSFET

`kind` is `pmos`. Pins, fields, ratings and the equations are the `nmos` ones, and every value stays positive, `threshold_voltage` and `body_diode_forward_voltage` included. The device is that `nmos` with each terminal voltage and the drain current negated, so it conducts when `V(gate) - V(source)` is below `-VTO`. `id` is negative when the channel sources current into a load tied to ground. When `body_diode_forward_voltage` is set, `V(drain) - V(source)` above it warns [`mosfet.body_diode`](diagnostics.md#mosfetbody_diode).

`packages/engine/tests/circuits/pmos-high-side` is a 5 V source, a P-channel MOSFET and 10 ohm to ground. The gate sits at 5 V, then 0 V, then 5 V. While it is on, `#m1.id` is negative and `#m1.p` is positive. `packages/engine/tests/circuits/pmos-sweep` steps that gate from 5 V down to 0 V. The drain stays near ground until `|Vgs|` passes `VTO`, then rises toward the source. Both use the FDN340P fit from `parts/pmos-fdn340p-sot23`.

### NE555

`kind` is `ne555`. Pins are `gnd`, `trig`, `out`, `reset`, `cont`, `thres`, `disch` and `vcc`, in package order. `packages/engine/tests/circuits/ne555-led` is the astable of TI SLFS022K Figure 6-5, 10 kohm and 47 kohm with 10 uF, driving an LED through 220 ohm. Its values cite SLFS022K, and its ladder cites the schematic of the pin-compatible LM555, TI SNAS548D.

```json
{
  "name": "u1",
  "kind": "ne555",
  "pins": {
    "gnd": "gnd", "trig": "thr", "out": "out", "reset": "vcc",
    "cont": "cont", "thres": "thr", "disch": "dis", "vcc": "vcc"
  },
  "ladder_resistance": { "value": 5000.0, "unit": "ohm" },
  "reset_threshold": { "value": 0.7, "unit": "V" },
  "discharge": {
    "on_resistance": { "value": 18.75, "unit": "ohm" },
    "off_resistance": { "value": 250000000.0, "unit": "ohm" }
  },
  "supply_resistance": { "value": 1875.0, "unit": "ohm" },
  "output": {
    "high_drop": { "value": 0.9, "unit": "V" },
    "high_resistance": { "value": 8.0, "unit": "ohm" },
    "low_drop": { "value": 0.016666666666666666, "unit": "V" },
    "low_resistance": { "value": 16.666666666666668, "unit": "ohm" }
  }
}
```

The model is the ladder, three comparators and SLFS022K Table 6-1.

- Three `ladder_resistance` resistors run from VCC to CONT, from CONT to an internal lower node, and from that node to GND. CONT is the pin, so a source or a load on it moves both thresholds. The lower node is not observed.
- TRIG reads high above the lower node, THRES above CONT, and RESET above GND by more than `reset_threshold`. Each is a watch, described in [Chip events](engine.md#chip-events). No comparator has an offset, hysteresis, or input current.
- RESET low resets the latch. Otherwise TRIG low sets it. Otherwise THRES high resets it. Otherwise it holds. The table is read on levels, not edges.
- OUT follows the latch. Set, OUT is `output.high_drop` under VCC behind `output.high_resistance`. Reset, OUT is `output.low_drop` over GND behind `output.low_resistance`. Its current flows to the chip's own VCC and GND pins. The drops are sources, so source stepping scales them.
- DISCH has `discharge.on_resistance` to GND while the latch is reset, and `discharge.off_resistance` while it is set.
- `supply_resistance` runs from VCC to GND, the chip's quiescent current.
- There is no propagation delay.

| Field | Unit | Rule |
| --- | --- | --- |
| `ladder_resistance`, `supply_resistance` | `ohm` | the resistor's |
| `discharge.on_resistance`, `discharge.off_resistance` | `ohm` | the resistor's |
| `output.high_resistance`, `output.low_resistance` | `ohm` | the resistor's |
| `reset_threshold` | `V` | greater than 0, else rule `positive` |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |

A break is `netlist.value` with the dotted field, such as `discharge.off_resistance`. A wrong unit is `netlist.unit` with the same field.

The latch's state is the chip's only state. It is not a netlist field. The operating point settles it, as described in [Chip events](engine.md#chip-events).

A chip has no `ratings` field and no `i`, `v`, or `p`. Its logic levels are refs of their own, described in [Refs](#refs). It is a DC path from VCC to CONT, CONT to GND, VCC to GND, OUT to VCC, OUT to GND, and DISCH to GND, in either latch state. A net reached only through TRIG, THRES, or RESET floats.

### ATmega328P

`kind` is `atmega328p`, an ATmega328P running firmware, Microchip DS40002061B. Pins are the 28-pin DIP's, named as Figure 1-1 prints them and listed in package order: `PC6`, `PD0` to `PD4`, `VCC`, `GND_8`, `PB6`, `PB7`, `PD5` to `PD7`, `PB0` to `PB5`, `AVCC`, `AREF`, `GND_22`, and `PC0` to `PC5`, then `ADC6` and `ADC7`. The two ground pins carry their pin numbers, because a pin name is unique. The DIP's 28 are required, so an unused one sits on a net of its own. `ADC6` and `ADC7` are the TQFP's two inputs of the ADC alone (§1.1.9), with no port behind them, so they join nothing at DC. A part may leave either out, as the DIP has neither, and the ADC reads 0 V on a channel whose pin the part leaves out. `GND_8` and `GND_22` name one net: Figure 1-1 names both pins `GND`, and §1.1.2 gives that pin one function, ground. A part that puts them on two nets is `netlist.same_net` on its `GND_22` pin.

The document in [`atmega328p.json`](../../packages/engine/tests/circuit/runs/documented/atmega328p.json) runs `packages/engine/tests/firmware/toggle.S` at 16 MHz into 1 kohm on PB5. `cx1` and `cx2` are the crystal's load capacitors and `cref` decouples `AREF`. Each is held at 0 V at the operating point, which gives its net a DC path.

`packages/engine/tests/firmware/toggle.S` drives PB5 low at cycle 2, high at cycle 4, and toggles it every 100 cycles after that. A cycle of a 16 MHz crystal is 62,500 ps, so PB5 rises at 250,000 ps, falls at 6,500,000 ps, and rises again at 12,750,000 ps. Each edge lands at its picosecond, as [engine.md](engine.md#active-chips) says, and `#u1.logic.PB5` changes there.

`packages/engine/tests/circuits/atmega-blink` is this part with these values running `packages/engine/tests/firmware/blink.S`, which toggles PB5 at cycle 4 and every 8,000,000 cycles after, 0.5 s. PB5 drives the WP7113ID of `packages/engine/tests/circuits/led-5v` through 220 ohm to ground, so the LED blinks at 1 Hz with 12.5 mA on. Its 4 s run is four blinks, on a 10 ms grid.

`packages/engine/tests/circuits/atmega-button` is this part with these values running `packages/engine/tests/firmware/button.S`. A push button connects PD2 to ground. PD2's pull-up holds the pin high while the button is open, and the loop copies the inverse of PIND2 onto PB5, so the LED is on while the button is held. The contact bounces and the firmware does not debounce, so the LED follows the bounces a pass of the loop can sample. Seed 26 is the smallest seed that leaves one closed level shorter than a pass, and the LED does not follow that level. Its 1 s run is three presses of 200 ms, on a 10 ms grid.

`packages/engine/tests/circuits/atmega-analog-serial` is this part with these values running `packages/engine/tests/firmware/analog_serial.S`. A 10 kohm potentiometer sits across VCC and ground with its wiper on PC0, which is ADC0. Its position is 1023/2048, so the wiper is in the middle of ADC step 512. The firmware prints that code as decimal on TXD, one line per reading. The 19 ms run prints three lines on a 20 us grid, and its `traces/serial.csv` holds their bytes.

`packages/engine/tests/circuits/atmega-serial-echo` is this part with these values running `packages/engine/tests/firmware/serial_echo.S`. A `serial` source named `vrx` drives PD0 through 1 kohm. Its events send the byte `"1"` at 1 ms and the bytes `"0hi"` at 5 ms, both at 9600 baud. The firmware echoes each byte on TXD and drives PB5 from `'1'` and `'0'`. PB5 drives the WP7113ID of `packages/engine/tests/circuits/led-5v` through 220 ohm. The 12 ms run is on a 100 us grid, and its `traces/serial.csv` holds the four echoes.

`packages/engine/tests/circuits/atmega-fade` is this part with these values running `packages/engine/tests/firmware/fade.S`. PB1, which is OC1A, drives the WP7113ID of `packages/engine/tests/circuits/led-5v` through 220 ohm to ground. Timer1 is 8-bit phase-correct PWM with prescaler 64, about 490 Hz, and OC1A is non-inverting. `OCR1A` steps by 5 every 30 ms and reverses at 0 and 255. Its 1.57 s run climbs from off to full on and starts back down, on a 100 us grid.

`packages/engine/tests/circuits/atmega-i2c-scan` is this part with these values running `packages/engine/tests/firmware/sketch/i2c_scan.hex`, a Wire scanner. 4.7 kohm resistors pull PC4, SDA, and PC5, SCL, up to VCC, and nothing else is on the bus. The sketch probes each address from 1 to 126, none answers, and it prints `no devices` at 115200 baud. The 20 ms run is on a 100 us grid. Its `traces/i2c.csv` holds a START, an SLA+W with no acknowledge and a STOP for each address.

| Field | Unit | Rule |
| --- | --- | --- |
| `firmware` | Intel HEX text | records 00 to 05, an end record, every byte inside the 32 KB flash |
| `clock_hz` | `Hz`, a JSON integer | greater than 0 and at most 4294967295, else rule `positive` or `netlist.syntax` |
| `fuses.low`, `fuses.high`, `fuses.extended` | a JSON integer from 0 to 255 | the clock and mode rules below, else rule `unsupported` |
| `bootloader` | `"optiboot"` | optional, else `netlist.syntax` |
| `start` | `"first_instruction"` or `"power_on"` | optional, `"first_instruction"` when left out, else `netlist.syntax` |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `output.high_resistance`, `output.low_resistance` | `ohm` | the resistor's |
| `pull_up_resistance`, `reset_pull_up_resistance` | `ohm` | the resistor's |
| `leakage_resistance` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `reset_threshold.low`, `reset_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `active_current` | `A` | optional, the resistor's |
| `reset_current` | `A` | optional, the resistor's |

A break is `netlist.value` with the dotted field, such as `input_threshold.high`, and a wrong unit is `netlist.unit` with the same field. A threshold's `low` must be at most its `high`. Above it is rule `above_high` on `low`.

`firmware` is the program as Intel HEX text, one record a line, in one JSON string. Parse reads it into flash from address 0. Record 00 places data, 01 ends the file, 02 and 04 move the base address, and 03 and 05 name a start address, which a part at reset does not use. The address field of record 01 is ignored the same way. A gap between records is erased flash, `0xFF`. Each byte is placed once. A line that is not a record, an end record with data, a bad checksum, any other record type, a record after the end, no end record, a byte at or past 32768, and a byte an earlier record placed are each `netlist.firmware` with the line and the rule. `packages/engine/scripts/firmware.sh` builds the repo's own programs.

`fuses` are the three bytes as programmed, so a programmed bit is 0 (Tables 28-6, 28-8 and 28-9). The model runs a crystal or ceramic resonator on `PB6` and `PB7`, `CKSEL` 0110 to 1111 in Table 9-1, and `clock_hz` is its frequency. A fuse setting the model does not run is `netlist.value` rule `unsupported` with the byte's field and its value:

- on `fuses.low`, any other `CKSEL`, because the model's only clock is the crystal at `clock_hz`. The factory low fuse, `0x62`, selects the internal RC oscillator and is `unsupported`.
- on `fuses.low`, a programmed `CKOUT`, because the model drives no clock on `PB0`.
- on `fuses.high`, a programmed `DWEN`, because the model has no debugWIRE on `RESET`.
- on `fuses.high`, a programmed `BOOTRST` with no `bootloader`, because the image runs from word 0, and a real part would start in the boot section (Table 12-7).
- on `fuses.extended`, a reserved `BODLEVEL`, 000 to 011 in Table 29-12, which names no level.

`CKSEL0` with `SUT`, `CKDIV8`, `RSTDISBL`, `WDTON`, and `BODLEVEL` act as [avr.md](avr.md#fuses) says. `BOOTSZ` places the boot section's first word, where a programmed `BOOTRST` starts the chip (Table 27-13). The model reads nothing of `SPIEN` or `EESAVE`.

`bootloader` names what the boot section holds. `"optiboot"` is Arduino's Optiboot for the ATmega328P at 16 MHz, which [avr.md](avr.md#power-on) describes. With `BOOTRST` programmed, a reset runs its way to the sketch. After a reset from `RESET` it first waits for an upload, flashing `PB5`, until its watchdog resets the chip, and a byte on `RXD` in that wait ends the run with [`chip.unsupported_setting`](diagnostics.md#chipunsupported_setting), peripheral `Optiboot`. With `BOOTRST` unprogrammed it never runs. `firmware` is still the sketch alone, from word 0.

`start` is where the run begins. `"first_instruction"` puts the first instruction at 0 ps, with the start from reset already over, so a netlist written before the field keeps its meaning. `"power_on"` starts the chip as the supply comes up at 0 ps: it holds in reset for the delay its fuses set, sets `PORF`, and fetches from the reset vector after it. The catalog's ATmega328P parts name `"power_on"`.

The model is the core and its adapter in [avr.md](avr.md#behind-the-seam). Each port pin drives high through `output.high_resistance` from `VCC`, drives low through `output.low_resistance` into `GND_8`, pulls up through `pull_up_resistance` to `VCC`, or is off, as the firmware sets it. In each of those states it also leaks through `leakage_resistance` to `VCC` and through another to `GND_8`. It reads high above `input_threshold.high` times `V(VCC) - V(GND_8)` over `GND_8`, and low at or below `input_threshold.low` times it. `PC6` is `RESET` while `RSTDISBL` is unprogrammed. It then pulls up through `reset_pull_up_resistance`, leaks as an I/O pin does, and reads through `reset_threshold`, and a low level holds the chip in reset. While `V(VCC) - V(GND_8)` is below the power-on threshold, 1.4 V rising and 1.3 V falling, the power-on reset holds the chip instead, and a low `RESET` then is no external reset, as [avr.md](avr.md#which-reset-a-supply-makes) says. The ADC samples `PC0` to `PC5`, `ADC6` and `ADC7` when the part wires them, `AVCC` and `AREF` against `GND_22`. With `active_current`, a conductance of `active_current / 5 V` joins `VCC` to `GND_8` while the core runs, so it draws `active_current` at a 5 V supply and scales with it, as the op-amp's `supply_current` does. With `reset_current`, the conductance is `reset_current / 5 V` instead while a reset, from power-on, `RESET` low, a brown-out, or the post-reset start-up time-out, holds the chip. With `"start": "power_on"` that reset holds the chip from 0 ps, so the operating point draws it too, and the hold lasts until the start from reset ends. With `"first_instruction"` the chip runs from 0 ps, and the operating point draws `active_current`. The catalog's ATmega328P takes 2.0 mA there, DS40002061B Figure 31-377 on the 5.0 V curve at 16 MHz, against its 11.4 mA running. Without `reset_current` the chip draws `active_current` in reset too, and without either the core draws nothing, so a netlist written before the fields keeps its meaning. The conductance joins no new DC path, since every port pin's leakage already joins `VCC` to `GND_8`.

The example's values but one are typical curves at VCC = 5 V, read by eye, not digitized. `leakage_resistance` is derived from a bound. All are the documented defaults to copy.

| Field | Value | Reading |
| --- | --- | --- |
| `output.*_resistance` | 25 ohm | Figures 31-353 and 31-355 at 25 C: about 0.45 V at 20 mA sunk and 0.55 V under VCC at 20 mA sourced, 22.5 and 27.5 ohm. Both sides take 25 ohm, between the two, which also matches a bench fit, so an eye reading is not frozen as a measured difference. |
| `output.*_drop` | 0 V | Both curves start at their rail at 0 mA. |
| `pull_up_resistance` | 35,714 ohm | Figure 31-348, about 140 uA at 0 V, straight to 0 at 5 V. |
| `reset_pull_up_resistance` | 46,296 ohm | Figure 31-351, about 108 uA at 0 V. |
| `input_threshold` | 0.42 and 0.52 | Figures 31-357 and 31-356, about 2.1 V falling and 2.6 V rising. |
| `reset_threshold` | 0.42 and 0.44 | Figures 31-360 and 31-359, about 2.1 V falling and 2.2 V rising. |
| `leakage_resistance` | 5.5 Mohm | Derived from Table 30-1, which bounds `IIL` and `IIH` at 1 uA at VCC = 5.5 V. With the pin at one rail, 5.5 V across 5.5 Mohm to the other is that 1 uA. It is an approximation: the leakage at its bound, written as a resistance. Table 30-1 gives `RESET` no bound of its own, and `PC6` takes the I/O pin's. |

Table 30-1's limits are wider. The pull-up there is 20 to 50 kohm and the reset pull-up 30 to 60 kohm. `VIL` is at most 0.3 VCC and `VIH` at least 0.6 VCC, where a read is ensured, not where it trips, and `RESET`'s are at most 0.1 VCC and at least 0.9 VCC. A corner run takes one of those limits instead.

Each port pin, `PC6` included, is a DC path to `VCC` and to `GND_8` in every drive state, through its leakage, and the solve stamps that leakage in every state. An output stage beside it moves the pin by about 5 ppm of the supply. A net that only an off pin holds solves on that leakage, not on gmin. `AREF` is a DC path to `GND_8`, for the reference input's 32 kohm (Table 29-15), which the solve does not stamp. With the chip's own reference in use the sheet wants at most a capacitor there (§24.5.2), and a conversion against an `AREF` nothing drives is [`net.undriven`](diagnostics.md#netundriven). `PB6`, `PB7`, `ADC6` and `ADC7` join nothing, so a net reached only through them is `net.floating`. So is a net reached only through `AVCC`. §1.1.7 makes `AVCC` the supply of the ADC and of `PC3` to `PC0`, and says it must be connected to `VCC` even when the ADC is unused. The model draws every pin's stages, `PC3` to `PC0` included, from `VCC`, and reads `AVCC` only at an ADC sample, so it joins nothing. That is the datasheet's circuit while `AVCC` is wired to `VCC`, and an `AVCC` left on a net of its own is reported. An unused port pin on a net of its own is not. An off pin with no load sits at half the supply, inside the band between the defaults' `input_threshold.low` and `input_threshold.high`, so it reads low from power-on and then keeps its last level. Thresholds that put half the supply outside the band read it as that side.

`ratings` is optional, and a part without it is unrated. Its five keys are required, and each is a value object or `null`, as [Ratings](#ratings) says. `pin_current` bounds each port pin's current, and `supply_current` the current through `VCC` and through `GND_8`, both in `A`. `rail_margin` is how far, in `V`, a pin may go below `GND_8`, and every pin but `VCC` and `RESET` above `VCC`. `reset_voltage` is the most `PC6` may sit above `GND_8` while it is `RESET`, and `supply_voltage` the most `VCC` may. The optional `supply_min` and `supply_max` are the operating range of `VCC` over `GND_8`, 1.8 V to 5.5 V in §29.2. The documented values are DS40002061B §29.1's absolute maxima, page 308:

| Key | Value | §29.1 |
| --- | --- | --- |
| `pin_current` | 0.04 A | DC Current per I/O Pin, 40.0 mA |
| `supply_current` | 0.2 A | DC Current VCC and GND Pins, 200.0 mA |
| `rail_margin` | 0.5 V | Voltage on any Pin except RESET with respect to Ground, -0.5 V to VCC + 0.5 V |
| `reset_voltage` | 13.0 V | Voltage on RESET with respect to Ground, -0.5 V to +13.0 V |
| `supply_voltage` | 6.0 V | Maximum Operating Voltage, 6.0 V |

[`atmega328p-ratings.json`](../../packages/engine/tests/circuit/runs/documented/atmega328p-ratings.json) holds this `ratings` object.

The run works out each port pin's current from the row and the drive the firmware has in force: the output stage, the pull-up and both leakages above, out of the pin into the circuit. `VCC`'s current is the sum every port pin draws from `VCC`, and `GND_8`'s the sum every port pin sinks into it. With `active_current` or `reset_current`, both sums also hold the core's own draw through the conductance in force for that row. [diagnostics.md](diagnostics.md#ratingcurrent) says how the run reports a current over its rating, and [diagnostics.md](diagnostics.md#ratingvoltage) a pin outside its window. These are the model's numbers. The stage is linear, so a pin shorted to the other rail reads 200 mA at 5 V, about twice a real driver's. The diode from ground conducts below `GND_8`, and the diode to `VCC` is left out, so a pin above `VCC` draws no clamp current.

An ATmega328P has no `i`, `v`, or `p`. Its logic signals are its watched pins, described in [Refs](#refs).

`packages/engine/tests/circuits/atmega-board-blink` places this part on the development board fragment and runs `packages/engine/tests/firmware/sketch/blink.hex`. `packages/engine/tests/circuits/atmega-board-button` is that fragment running `blocks/nano-button-led/build/button.ino.hex`, with a switch from `d2` to `v5` and a 10 kohm pull-down to `gnd`. `packages/engine/tests/circuits/atmega-board-knob` is that fragment running `packages/engine/tests/firmware/sketch/knob.hex`, with a knob's two contacts on `d2` and `d3`, and the sketch prints a count for each.

### SPI replay

`kind` is `spi_replay`, an SPI host that replays a list of transactions. The engine's own tests use it, and no part file can name it. It is an active chip with no clock of its own, and its records are the transactions, as [engine.md](engine.md#records) says. Pins are `VCC`, `GND`, `CS`, `SCLK` and `D0` to `D3`. Every pin is required.

`packages/engine/tests/circuits/spi-replay` replays a display panel's start-up on a 3.3 V supply at 40 MHz. Each register write is the opcode 0x02 and a 24-bit address that holds the command in its middle byte, all on one lane, then the parameters on one lane. The pixel write is the opcode 0x32 and the address 0x002C00 on one lane, then two bytes on four lanes with CS held, then two more bytes alone, which continue it. The part below shows that pixel write's two events, and the example's other five are the register writes around it:

```json
{
  "name": "rp1",
  "kind": "spi_replay",
  "pins": {
    "VCC": "v3v3", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
    "D0": "d0", "D1": "d1", "D2": "d2", "D3": "d3"
  },
  "clock_hz": { "value": 40000000, "unit": "Hz" },
  "output": {
    "high_drop": { "value": 0.0, "unit": "V" },
    "high_resistance": { "value": 25.0, "unit": "ohm" },
    "low_drop": { "value": 0.0, "unit": "V" },
    "low_resistance": { "value": 25.0, "unit": "ohm" }
  },
  "events": [
    {
      "t_ps": 50000000,
      "phases": [{ "bits": 8, "lanes": 1, "value": 50 }, { "bits": 24, "lanes": 1, "value": 11264 }],
      "lanes": 4, "bytes": [248, 0], "cs": "held"
    },
    { "t_ps": 52000000, "phases": [], "lanes": 4, "bytes": [7, 224], "cs": "released" }
  ]
}
```

The model is the bus's idle levels and the list.

- `CS` drives high and `SCLK` and `D0` to `D3` drive low for the whole run, SPI mode 0's idle levels. High is `output.high_drop` under `VCC` behind `output.high_resistance`, and low is `output.low_drop` over `GND` behind `output.low_resistance`. The drops are sources, so source stepping scales them.
- Each event is one transaction from `t_ps`. Its `phases` run first, in order, each `bits` bits of `value`, most significant first, on `lanes` lanes. Then `bytes` run on `lanes` lanes. A phase takes `ceil(bits / lanes)` SCLK cycles, and the bytes take `ceil(8 * count / lanes)`. The event ends at `t_ps + floor(cycles * 10^12 / clock_hz)` picoseconds, computed in 128-bit arithmetic.
- `cs` is `held` or `released`, the chip select at the event's end. A transaction with no phases after one that ends `held` continues it.
- The event is sent as a `Spi` record at its end, with the nets of the part's `CS`, `SCLK` and `D0` to `D3` pins. No trace that reads a net shows the transfer. `traces/link.csv` holds it, as [run-folder.md](run-folder.md#traces) says.

| Field | Unit | Rule |
| --- | --- | --- |
| `clock_hz` | `Hz`, a JSON integer | greater than 0 and at most 4294967295, else rule `positive` or `netlist.syntax` |
| `output.high_resistance`, `output.low_resistance` | `ohm` | the resistor's |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `events[k].phases[j].bits` | count | an integer from 1 to 32 |
| `events[k].phases[j].value` | count | an integer below `2^bits` |
| `events[k].phases[j].lanes`, `events[k].lanes` | count | 1, 2 or 4 |
| `events[k].bytes` | count | integers from 0 to 255 |

A `bits`, `value` or `lanes` outside its rule, a byte above 255, and a `cs` other than `held` or `released` are `netlist.syntax`. An event that breaks a schedule rule is `netlist.schedule` on field `events`, with the `serial` waveform's rules: `at_zero`, `not_increasing`, `overlap` and `overflow`, and `same_state` for an event with no phases and no bytes, which sends nothing. An event that starts exactly when the previous one ends is legal.

A `spi_replay` has no `ratings` object and no `i`, `v`, or `p`. It has no logic signals. It joins `CS`, `SCLK` and `D0` to `D3` each to `VCC` and to `GND`, through the stage its drive stamps.

### ST77916

`kind` is `st77916`, the controller of a round 360 by 360 TFT panel on a QSPI bus. It is an active chip with no clock of its own. It takes the `Spi` records whose chip select and clock are on its `CS` and `SCLK` nets and the `Duty` records on its `BLK` net, as [engine.md](engine.md#records) says. Pins are `VCC`, `GND`, `CS`, `SCLK`, `D0` to `D3`, `RST`, `TE` and `BLK`. Every pin is required.

`packages/engine/tests/circuits/st77916-replay` puts it on a `spi_replay` at 80 MHz and 3.3 V. The replay sends a short start-up, then closes seven pixel writes, each a pattern with more than one value. The start-up is `SWRESET`, `SLPOUT`, `COLMOD` 0x55, `MADCTL`, `CASET`, `RASET` and `DISPON`, then four writes to registers the model stores and does not run. One write overfills its window and wraps. One is a `RAMWRC` that continues a `RAMWR`. `packages/engine/scripts/st77916_example.py` writes the example and its replay list, `events.json`. The panel part is:

```json
{
  "name": "lcd1",
  "kind": "st77916",
  "pins": {
    "VCC": "v3v3", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
    "D0": "d0", "D1": "d1", "D2": "d2", "D3": "d3",
    "RST": "rst", "TE": "te", "BLK": "v3v3"
  },
  "output": {
    "high_drop": { "value": 0.0, "unit": "V" },
    "high_resistance": { "value": 25.0, "unit": "ohm" },
    "low_drop": { "value": 0.0, "unit": "V" },
    "low_resistance": { "value": 25.0, "unit": "ohm" }
  },
  "input_threshold": {
    "low": { "value": 0.3, "unit": "1" },
    "high": { "value": 0.7, "unit": "1" }
  }
}
```

The model is the panel's command set and its frame memory.

- A command is one 32-bit word, `opcode << 24 | command << 8`, the first 32 bits `CS` carries: a transaction's phases, then its bytes, on through each transaction that ends with `CS` held until the word is whole. Bits 16 to 23 are ignored, and so is the page byte, the low eight bits. The opcode says how many lanes the data after the word takes, for a register command and a pixel write alike: 0x02 one, 0xA2 two, 0x32 four, and 0x38 four with the word's low 24 bits on four too (ST77916 V1.0, pp. 69 and 71). So a library may send `RAMWR` alone under 0x02 and its pixels under 0x32. Opcode 0x0B reads a register, which the model does not run, feature `read`. The SPI replay of this example sends the word as an 8-bit command phase and a 24-bit address phase, and ESP-IDF's `esp_lcd` sends it as four bytes of data on one lane. The model checks the data lanes only on the bytes after the word, because a transaction with no such bytes clocks no data. Any other opcode, or bytes after the word on the wrong lanes, drops the command and its data until `CS` is released, rule `command`. Phases past the word's 32 bits do the same, and so do a bit of the word on other lanes than its opcode says, a phase or bytes, and a release of `CS` before the word is whole. A continuation whose data lanes do not match drops that transaction's data, and a release still closes the open command. A transaction with phases while a command is open is dropped, rule `command`, and a release still closes the open command.
- A transaction that ends with `CS` held leaves its command open, and the next transaction's bytes continue it. A command closes when `CS` is released, or when `RST` goes low. `CS` is the sender's own, in its transactions, or a plain output on the `CS` pin, as when the firmware drives it as a GPIO. The panel reads the pin through `input_threshold`. While it reads low, `CS` is held whatever a transaction says, and its rise releases it. A change of it while a transaction runs drops that transaction, rule `cs_in_transfer`, as [engine.md](engine.md#records) says.
- A register command runs when it closes. `SWRESET` (0x01) resets the registers. `SLPIN` and `SLPOUT` (0x10, 0x11) set the sleep flag, `INVOFF` and `INVON` (0x20, 0x21) the inverted flag, and `DISPOFF` and `DISPON` (0x28, 0x29) the display flag. `CASET` and `RASET` (0x2A, 0x2B) take a big-endian start and end, both ends included, the end at or after the start. The chip's frame memory is 360 columns by 390 rows, so `CASET` ends below 360 and `RASET` below 390, and with `MADCTL`'s bit 0x20 the other way round (pp. 172 and 174). `MADCTL` (0x36) and `COLMOD` (0x3A) take one byte. A byte of these four that never came keeps its value (p. 58). `TEOFF` and `TEON` (0x34, 0x35) and `TESLWR` (0x44) set `TE`, below. A `CASET` or `RASET` out of range changes nothing, rule `command`. Every other register command replaces the stored bytes of that command and is never run. The panel keeps the last bytes of each such command, at most 256 commands. `registers` in the panel state is how many of those commands it holds.
- `RAMWR` (0x2C) sets the next pixel to the window's first column and row as it is accepted, with or without data after it (p. 175), and `RAMWRC` (0x3C) goes on from the last pixel. Each two bytes are one pixel, kept in the frame memory in the order they arrived. Firmware that sends the high byte first, as this example does and as `COLMOD` 0x55 on this panel expects, gives big-endian RGB565. A reader must not assume little-endian. A pixel goes along its row, to the next row at the window's last column, and back to the first row after the last one. A pixel past the 360 rows or columns the glass has is taken and not shown. `MADCTL` maps each pixel into the frame memory. Bit 0x40 mirrors the column, bit 0x80 mirrors the row, and then bit 0x20 exchanges them. That order is this model's choice until a capture from a real panel checks it. The other bits stay in the byte and move no pixel. A pixel write needs `COLMOD`'s low three bits to be 5, 16 bits a pixel. Otherwise it is dropped with its data, feature `pixel_format`.
- `glass_settings` is what the panel's glass needs from the firmware, from the part that carries the glass. The controller drives many glasses, and each needs its own power, gamma and row timing. `list` is each command with its bytes, as hex text such as `"F0 28"`, in the order the glass maker sends them, and `file` is where a sketch gets them. The model runs none of these commands. It keeps which of the registers they set hold the list's bytes. Such a register sits on a page: gamma, command 2, test, CDC or GIP. `CSC1` to `CSC4` (0xF0 to 0xF3) open each page with an enable bit and, for every page but gamma, a pair of protection bits, and a reset closes them all (pp. 141 to 145). A command sent while its page is closed sets nothing, and the same command on two pages is two registers. Only the last value counts, so the order of the bytes on the bus does not. A register no command has set since the reset counts as different, because what it starts with on a given glass is not known.
- The model looks at the list each time a person sees a new picture: a pixel write that lands while the panel is on, awake, out of reset and lit, or the panel or its light turning on over a picture sent since the reset. It is lit at a duty above 0, else while `BLK` reads high through `input_threshold` or no other part is on its net. The first look of a start that finds a register missing or different is the warning [`chip.glass_settings`](diagnostics.md#chipglass_settings), up to 4 starts in a run. A setting sent later is judged at the next new picture. The picture stays as it is: no stripes or wrong colours are drawn. A register the sketch sets and the list does not have is not judged. A panel with no `glass_settings` is checked for nothing.
- A pixel write that took bytes is one row of `traces/display.csv` when it closes, as [run-folder.md](run-folder.md#traces) says. One that took none is no row.
- `RST` going low sets the sleep flag, clears the display and inverted flags, sets `MADCTL` to 0, `COLMOD` to 0x66, the window to 360 columns by 360 rows, turns `TE` off, and drops every stored register. Power-on does the same, with the window over all 390 rows. `SWRESET` does as power-on does and keeps `MADCTL` and `COLMOD` (pp. 173, 174, 184 and 190). The frame memory keeps its pixels, and is all zero bytes at power-on.
- `RST` reads high above `input_threshold.high` times `V(VCC) - V(GND)` over `GND`, and low at or below `input_threshold.low` times it. It is a watch, described in [Chip events](engine.md#chip-events). Going low resets the panel and drops an open command with no row. While it is low the panel drops every transaction.
- `TE` is off and low after a reset, on from `TEON` or `TESLWR` to `TEOFF`, and low while the panel sleeps (pp. 124, 179 and 181). While on and awake it pulses 60 times a second, each pulse high for 1 ms and then low for 15.67 ms. The sheet gives a high of at least 1 ms and a low of at least 13 ms at 60 Hz (p. 125), so the 1 ms is the shortest a panel may give and an estimate. So is the 60 Hz: the frame rate registers are stored and do not move it. The first pulse starts one low after `TE` turns on or the panel wakes, because where in a refresh a command lands is not known. A `TEON` with bit 0 of its byte set asks for a pulse at each line, and a `TESLWR` with a line other than 0 for the pulse at that line. The model runs neither: `TE` pulses once a refresh, and the command is the feature `tearing_lines`. A missing byte of either counts as 0.
- `TE` high is `output.high_drop` under `VCC` behind `output.high_resistance`, and low is `output.low_drop` over `GND` behind `output.low_resistance`.
- `BLK` keeps the last `Duty` record it took as `brightness`. A record that releases the pin from its PWM clears it, so `brightness` is `null` again until the next duty. It changes no pixel.
- The panel waits for nothing. The 120 ms a real panel needs after `SWRESET` and `SLPOUT` is not kept, and sleep and the display flag change no pixel of the frame memory.
- The glass is round. Pixel `(x, y)` is on it when its centre, `(x + 0.5, y + 0.5)`, lies inside the circle of radius 180 about `(180, 180)`, the corner pixels 179 and 180 share on both axes. In doubled integers that is `(2x + 1 - 360)² + (2y + 1 - 360)² <= 360²`. No pixel's centre lies on the circle, because two odd squares never sum to 360², so the edge rule never decides a pixel. Row 0 holds columns 167 to 192, and 101780 pixels are on the glass.
- `INVON` shows the frame memory as written, and `INVOFF` shows each channel inverted. That is a board observation, not a datasheet reading. With the vendor start-up, which ends in `INVON`, a frame of red, green, blue, white and black bands written high byte first showed red, green, blue, white and black. The `inverted` flag after a reset is false, so firmware that skips `INVON` sees inverted colours on the glass.
- What the glass shows is drawn from the flags and the frame memory: transparent off the circle, opaque black while the display flag is clear, the panel sleeps, or `RST` is low, and otherwise each pixel as big-endian RGB565 under the `INVON` sense above. [run-folder.md](run-folder.md#what-the-glass-shows) gives every rule. `BLK` dims nothing there. A viewer applies `brightness`.

A dropped transaction is the warning `chip.protocol`, once per rule at its first time, and pixels in a format the model does not draw are the warning `chip.unmodeled_feature`. A transaction whose data lanes are not on the panel's own `D0` to `D3` is dropped as the warning `chip.link_miswired`, once at its first time. [diagnostics.md](diagnostics.md) has both.

| Field | Unit | Rule |
| --- | --- | --- |
| `output.high_resistance`, `output.low_resistance` | `ohm` | the resistor's |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`. `glass_settings` may be left out. An entry of its `list` that is not a command with up to 16 bytes, and a list that sets no register or more than 256 bytes of them, are `netlist.syntax`.

An `st77916` has no `ratings` object and no `i`, `v`, or `p`. Its logic signal is `RST`. It joins `TE` to `VCC` and to `GND` through the stage its drive stamps. `CS`, `SCLK`, `D0` to `D3`, `RST` and `BLK` draw no current, so each needs another DC path.

### CO5300

`kind` is `co5300`, the CO5300 from Chipone, sheet V0.01, 2023, the controller of a round AMOLED panel on a QSPI bus. It is the same part as an [`st77916`](#st77916): the same command words, `CS`, register commands, window, `TE`, `glass_settings` check and electrical fields. It has the same pins but no `BLK`, because its glass makes its own light. What follows is where its sheet differs.

- The frame memory is 480 columns by 480 rows, and a window ends inside it. The chip keeps that memory compressed (p. 6), so a real picture's colours may differ a little from what was sent. The model keeps every pixel as red, green and blue, a byte each.
- `glass` places the glass in the frame memory: its first column `x`, its first row `y`, and its `width` and `height`, which are the same number, because the glass is a circle. A 466 by 466 glass on column 6 is `{ "x": 6, "y": 0, "width": 466, "height": 466 }`. Without it the glass is the whole frame memory.
- Opcode 0x02 carries a register command or pixels on one lane. Four more carry `RAMWR` and `RAMWRC` alone: 0x72 the pixels on two lanes, 0x52 the word's low 24 bits and the pixels on two, 0x32 the pixels on four, and 0x12 both on four (p. 20). 0x03 reads a register back, feature `read`. 0x3B, 0x38 and 0xFF switch the whole bus to two or four lanes and back. The model does not take them, rule `command`.
- `COLMOD` (0x3A) takes 16, 18 and 24 bits a pixel, 5, 6 and 7 in its low three bits, or in bits 4 to 6 while bit 7 is set (pp. 135 and 176). A pixel of 18 bits is three bytes with the colour in the top six bits of each. Each channel widens to 8 bits by bit replication, an estimate. Any other format drops the write, feature `pixel_format`.
- A window starts at an even column and row and is an even number of each (7.5.21 and 7.5.22). The sheet does not say what a real panel does with an odd one. The model draws the pixels where they were sent, rule `odd_window`.
- Bit 7 of `C4h` opens the frame memory to the SPI bus, and a reset clears it (7.5.57). A pixel write before that draws nothing, rule `memory_closed`.
- `WRDISBV` (0x51) is the brightness, which a reset sets to 0, dark. Any other value `v` is `(v + 1) / 256` of full light (7.5.38). It is `dbv` in the panel state, and it changes no pixel. A real glass's light at each value is not known, so the straight line is an estimate.
- `MADCTL` (0x36) has three bits: 0x80 mirrors the row, 0x40 the column, and 0x08 swaps red and blue on the glass (7.5.29). The columns mirror over all 480, so a mirrored picture on a glass at column 6 lands two columns off, as the sheet has it. Any other bit moves no pixel, feature `panel_mode`. Arduino_GFX and M5GFX set such bits to turn the picture.
- `INVOFF` shows the frame memory as written, and `INVON` each channel inverted.
- `DSTBON` (0x4F) with bit 0 set is deep standby. The panel loses its picture and takes no command, rule `command`, until `RST` goes low (7.5.37).
- `PTLON`, `ALLPOFF`, `ALLPON`, `IDMON`, a `53h` that turns brightness control off or dimming on, and a `55h`, `58h`, `66h` or `C2h` other than 0 ask for a mode the model does not show, feature `panel_mode`.
- `FEh` picks the page every other command lands on. The commands above are on page 0. A command on another page is stored, and that page takes it once page 20h holds 5Ah in `F4h` and 59h in `F5h` (7.1 and 7.3). `glass_settings` checks those pages as an `st77916`'s does. The glass counts as lit while the brightness is above 0.
- `RST` going low, `SWRESET` and power-on all do the same: they set `MADCTL` to 0, `COLMOD` to 0x77, the window to columns and rows 0 to 453, the brightness and the page to 0, set the sleep flag, clear the display and inverted flags, and turn `TE` off. The frame memory keeps its pixels through either reset (p. 163). At power-on the sheet has it random, and the model all zero bytes.
- The sheet gives no pulse length for `TE`, so its pulse is the `st77916`'s. It gives no waits this model checks: the 120 ms after `SLPOUT` and after a reset are not kept.

A break of `glass` is `netlist.value` as an [`st7789`](#st7789)'s is, and rule `square` when its width and height differ. `ratings` is the `st77916`'s, with an optional `supply_min`.

### ST7789

`kind` is `st7789`, an ST7789V, the controller of a colour TFT panel on 4-wire SPI. It is an active chip with no clock of its own. It takes the `Spi` records whose chip select and clock are on its `CS` and `SCLK` nets, with their data on `DIN`, and the `Duty` records on its `BL` net, as [engine.md](engine.md#records) says. Pins are `VCC`, `GND`, `CS`, `SCLK`, `DIN`, `DC`, `RST` and `BL`. Every pin is required.

`packages/engine/tests/circuits/st7789-adafruit`, `packages/engine/tests/circuits/st7789-tft-espi` and `packages/engine/tests/circuits/st7789-faults` each put one on a `spi_replay` at 40 MHz and 3.3 V, with `DC` on a `steps` source. `packages/engine/scripts/tft_example.py` writes them, and [reference.md](reference.md#st7789) says what each sends and what checks it. The panel part of `st7789-adafruit`, a 240 by 240 module, is:

```json
{
  "name": "lcd1",
  "kind": "st7789",
  "pins": {
    "VCC": "v3v3", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
    "DIN": "d0", "DC": "dc", "RST": "rst", "BL": "v3v3"
  },
  "input_threshold": {
    "low": { "value": 0.3, "unit": "1" },
    "high": { "value": 0.7, "unit": "1" }
  },
  "glass": { "x": 0, "y": 0, "width": 240, "height": 240 }
}
```

The model is the controller's command set, its frame memory of 240 columns and 320 rows, and its waits, read from the ST7789V sheet, version 1.6.

- The controller starts once `V(VCC) - V(GND)` rises to 1.65 V, `VDDI`'s minimum in section 7.2, and stops once it falls below 1.485 V. The sheet gives no falling threshold, so the 10 % band is a guess. Stopped, it takes no transaction and loses the frame memory. Starting again is a power-on reset. There is no upper bound.
- Each byte on `DIN` is a command while `DC` reads low, and a parameter or pixel byte of the last command while it reads high, at the level `DC` holds when the transaction ends. A transaction's phases stream first, most significant bit first, then its bytes, so a command may come as an 8-bit phase or as a byte of data. A transaction with a phase or data on more than one lane, or whose phases are not whole bytes, as 9-bit SPI's are, is dropped, rule `bus`. Where the bytes come as edges, as from software SPI or past a level shifter, it takes the level of `DIN` at each rise of `SCLK` while `CS` reads low, powered and out of reset, and each eighth bit ends a byte. A rise of `CS`, a reset or a record drops the bits of a byte that is not whole. A transaction that reads is taken as a write, and the host reads what `MISO` holds, as [engine.md](engine.md#spi-targets) says.
- A release of `CS` pauses the open command, and the next transaction goes on with it. A command closes when the next command comes, when `RST` goes low, or when the controller stops.
- A register command runs once its last parameter comes. One the next command cuts short runs with the parameters it took and its old values for the rest, as section 8.5 has it, rule `command`.
- `SWRESET` (0x01) resets the registers but keeps `MADCTL` and `COLMOD`. `SLPIN` and `SLPOUT` (0x10, 0x11) set and clear sleep, `INVOFF` and `INVON` (0x20, 0x21) the inverted flag, and `DISPOFF` and `DISPON` (0x28, 0x29) the display flag. `CASET` and `RASET` (0x2A, 0x2B) take a big-endian start and end, both ends included. A start after its end changes nothing, rule `command`. An end past the frame memory is kept, and a pixel that lands past the frame memory is dropped, rule `command`, as sections 9.1.20 and 9.1.21 have it. Adafruit's start-up sets the columns to 0 to 240 and the rows to 0 to 320, one past the frame memory, and draws nothing there. `MADCTL` (0x36), `COLMOD` (0x3A) and `LCMCTRL` (0xC0) take one byte.
- `RAMWR` (0x2C) writes from the window's first column and row, and `RAMWRC` (0x3C) goes on from the last pixel. Each two bytes are one pixel, kept in the frame memory in the order they arrived, so firmware that sends the high byte first gives big-endian RGB565. A pixel goes along its row, to the next row at the window's last column, and back to the first row after the last one. The sheet disagrees with itself on both. The table in section 8.12 steps the column first with MV set too, while 8.12's text and section 9.1.33 step the row first, and the model follows the table, which is the order the Adafruit and TFT_eSPI drivers send a rotated rectangle in. Section 8.12 wraps a write past the window's last pixel to its first, while 9.1.33 says `RAMWRC` ignores those pixels, and the model wraps. `MADCTL`'s MV, 0x20, exchanges the column and the row, and then MX, 0x40, mirrors the frame memory column and MY, 0x80, its row, as Figure 33 lays out the frame memory. ML, 0x10, and MH, 0x04, set the order the glass refreshes in, which moves no pixel (section 9.1.28). They are stored and that order is not run, feature `panel_mode`. A pixel write needs `COLMOD`'s low three bits to be 5, 16 bits a pixel. Otherwise it is dropped with its data, feature `pixel_format`.
- Each of `LCMCTRL`'s XMY, XBGR, XMX and XMV bits, 0x40, 0x20, 0x08 and 0x02, that differs from its reset value 0x2C flips that bit of `MADCTL`, and XINV, 0x10, flips `INVON`, as section 9.2.10 has it. TFT_eSPI's start-up writes 0x0C, which flips the colour order. XGS, 0x01, flips the gate scan, which the model does not run, feature `panel_mode`.
- A pixel write that took bytes since its last row makes a row of `traces/display.csv` at each release of `CS` and when it closes, as [run-folder.md](run-folder.md#traces) says. A write whose pixels come in several transactions that each release `CS` makes one row for each, with the same window.
- A command that reads the controller back, 0x04, 0x09, 0x0A to 0x0F, 0x2E, 0x3E, 0x45, 0x52, 0x54, 0x56, 0x5F, 0x68 and 0xDA to 0xDC, answers nothing, feature `read`. `VSCRDEF` (0x33) and `VSCRSADD` (0x37) are stored. A `VSCRSADD` whose start differs from `VSCRDEF`'s top fixed area would move the picture, which the model keeps still, feature `scroll`. `PTLON` (0x12) and `IDMON` (0x39) are not modelled, feature `panel_mode`. Every other command, such as the power, porch and gamma settings a start-up sends, is stored and not run, with no warning. `registers` in the panel state is how many commands hold a stored write.
- The next command waits 5 ms after a reset ends, after `SWRESET`, and after `SLPIN` and `SLPOUT`. `SLPOUT` waits 120 ms after a reset ends and after `SWRESET` in sleep, and `SLPIN` 120 ms after `SLPOUT`, as Table 9 and sections 9.1.2, 9.1.11 and 9.1.12 have them. `SWRESET` cannot come during the sleep out sequence (9.1.2), which the model takes as the same 120 ms after `SLPOUT`. A command inside a wait still runs, rule `timing`. The glass keeps its reset and sleep picture, black, until 5 ms after `SLPOUT`, and no sooner than 120 ms after the reset ended.
- Power-on and `RST` going low set sleep, clear the display and inverted flags, and set `MADCTL` to 0, `COLMOD` to 0x06, `LCMCTRL` to 0x2C, and the window to the whole frame memory, and drop every stored register. `SWRESET` does the same but keeps `MADCTL` and `COLMOD`, and sets the window to the whole frame memory as MV lays it out. The frame memory keeps its pixels through both, and is all zero bytes at power-on.
- `DC` and `RST` read high above `input_threshold.high` times `V(VCC) - V(GND)` over `GND`, and low at or below `input_threshold.low` times it. Each is a watch, described in [Chip events](engine.md#chip-events). `RST` going low resets the controller and drops an open command with no row. While it is low the controller drops every transaction, and its waits start when it goes high.
- `BL` keeps the last `Duty` record it took as `brightness`. A record that releases the pin from its PWM clears it. It changes no pixel.
- `glass` places the glass in the frame memory: its first column `x`, its first row `y`, and its `width` and `height` in pixels, with MV clear. Without it the glass is the whole frame memory. A 240 by 240 module's glass is at the top, since Adafruit's library draws its rotation 0 with MY set on rows 80 to 319, which land on rows 239 to 0. Three optional flags say how the glass is built, each `false` when left out. `flip_x` scans its columns from the window's last, so its left column shows column `x + width - 1`, and `flip_y` its rows from the window's last. `inverted` is a glass built inverted, which shows each channel inverted from what `INVON` gives, so an IPS glass that shows true colour under `INVON` takes it. The controller still runs `INVON` as its sheet says.
- What the glass shows is drawn from the flags, the settings and the frame memory: opaque black while the display flag is clear, the controller sleeps, or `RST` is low, and otherwise each pixel of the window as big-endian RGB565 under the colour order and `INVON`. [run-folder.md](run-folder.md#what-the-glass-shows) gives every rule. `BL` dims nothing there. A viewer applies `brightness`.

A dropped transaction and a command that breaks a rule are the warning `chip.protocol`, once per rule at its first time. A feature named above is the warning `chip.unmodeled_feature`, once each at its first time. A transaction that uses a lane whose net is not `DIN` is dropped as the warning `chip.link_miswired`, once at its first time. [diagnostics.md](diagnostics.md) has both.

| Field | Unit | Rule |
| --- | --- | --- |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `glass.x`, `glass.y` | | a JSON integer inside the frame memory, else rule `range` |
| `glass.width`, `glass.height` | | a JSON integer from 1 to what the frame memory leaves past `x` or `y`, else rule `range` |
| `ratings.rail_margin`, `ratings.supply_voltage`, `ratings.supply_min` | `V` | greater than 0 |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`.

An `st7789` has no `i`, `v`, or `p`, and drives no pin. Its `ratings` object is optional, with `rail_margin` and `supply_voltage`, and an optional `supply_min`. With `ratings`, `VCC` over `supply_voltage` or below `-rail_margin`, and `CS`, `SCLK`, `DIN`, `DC` or `RST` outside `-rail_margin` to `VCC + rail_margin`, warn `rating.voltage`, and `VCC` under `supply_min` warns `rating.supply_low`. Its logic signals are `DC` and `RST`. `VCC`, `CS`, `SCLK`, `DIN`, `DC`, `RST` and `BL` draw no current, so each needs another DC path.

### ILI9341

`kind` is `ili9341`, an ILI9341 from Ilitek, document ILI9341_DS V1.11. It is the same part as an [`st7789`](#st7789): the same eight pins, the same 4-wire SPI records, the same `glass` and `ratings`, and the same commands. What follows is where its sheet differs. The frame memory is 240 by 320 (the title and section 7.5). 4-wire 8-bit SPI is IM[3:0] `0110` (section 7.1 and section 7.6.2).

- The interface supply floor is `VDDI` 1.65 V (section 2, and the `VDDI` pin in section 4). The controller starts and stops there as an `st7789` does.
- Power-on and a hardware reset set `COLMOD` to `66h`. Section 8.2.33 sets DPI and DBI to `110`, 18 bits. The command list in section 8.1 prints `06h` on Read Display Pixel Format, and the model follows 8.2.33. `SWRESET` leaves `MADCTL` and `COLMOD` unchanged (8.2.29 and 8.2.33). There is no `LCMCTRL`. `C0h` is stored with the other unmodelled commands and does not warn.
- `MADCTL` bits are the same places: `MY` `80h`, `MX` `40h`, `MV` `20h`, `ML` `10h`, `BGR` `08h`, `MH` `04h` (8.2.29). `ML` and `MH` are the refresh order. They are stored and move no pixel, feature `panel_mode`. The sheet disagrees with itself on the write order. Section 9.3's counter table steps the column first for every MADCTL B7, B6 and B5 setting. A completed pixel increments the column counter and leaves the page counter. Sections 8.2.24 and 8.2.34 step the page first when B5 is set. The model follows 9.3. A write past the window is ignored in 8.2.34, and wraps when `WEMODE` is 1. `WEMODE` resets to 1 (8.3.28), so the model wraps. Section 9.3 wraps the same way.
- `INVON` inverts every bit from the frame memory to the display and leaves the memory unchanged (8.2.16). The reset state is inversion off.
- `RAMWR` (`2Ch`) and `RAMWRC` (`3Ch`) are both on the sheet (8.2.22 and 8.2.34). A 16-bit pixel on the 4-line bus is RGB565, high byte first, the most significant bits `Rx4`, `Gx5` and `Bx4` (7.6.2 notes 1 and 2). Any `COLMOD` whose low three bits are not 5 drops the write, feature `pixel_format`. `RAMWR` is available in Sleep In and writes. `RAMWRC` is not (8.2.34). The model warns rule `command` and does not write those pixels.
- Sleep in keeps the memory and blanks the display (8.2.11). Sleep out and sleep in each wait 5 ms before the next command, sleep in waits 120 ms after sleep out, and sleep out waits 120 ms after sleep in (8.2.11 and 8.2.12). `SWRESET` waits 5 ms, and when it is sent in Sleep Out it waits 120 ms before the next Sleep Out (8.2.2). It cannot be sent during the sleep out sequence. The model takes that sequence as the 120 ms after `SLPOUT`, which 8.2.2 does not time. A command inside a wait still runs, rule `timing`. After `RESX` rises, the next command waits 5 ms and `SLPOUT` waits 120 ms (15.4 note 7). The frame memory is kept through `SWRESET` and a hardware reset, and is random at power-on (8.2.22). The model uses zeros for that random memory.
- A column past `00EFh` with `MV` clear, or a page past `013Fh`, is ignored by the sheet (8.2.20 and 8.2.21). The model keeps the window and drops the pixel that lands past the frame memory, rule `command`.
- Reads are `04h`, `09h`, `0Ah` to `0Fh`, `2Eh`, `3Eh`, `45h`, `52h`, `54h`, `56h`, `5Fh` and `DAh` to `DCh` (8.2). Each answers nothing, feature `read`. `PTLON` and `IDMON` are not modelled, feature `panel_mode`. Scroll is stored and not run, feature `scroll`, as on an `st7789`.

### GC9A01

`kind` is `gc9a01`, a GC9A01A from GalaxyCore, rev 1.0, 2019-07-02, LCD-DST-3014. It is the same part as an [`st7789`](#st7789) on the bus and the pins. The frame memory the model uses is 240 by 240. The introduction and section 5.3.1 display columns and pages `0000h` to `00EFh`. Section 5.1 locates each pixel by a (Page, Column) address (Y, X). Its map runs from `(00,00)h` to `(EF,13F)h`, pages `00h` to `EFh` and columns up to `13Fh`, and calls the RAM 320 by 18 by 240 bits. The model follows 5.3.1. 4-wire 8-bit SPI is IM[3:0] `1111` (section 3.2).

- The interface supply floor is `IOVCC` 1.65 V to 3.3 V (section 1), and the `VDDI` pin in section 3.2 names the same range. The controller starts and stops there as an `st7789` does.
- Power-on and a hardware reset set `COLMOD` to `66h` (6.2.22). There is no `LCMCTRL`. The command list (6.1) has no `00h` and no `01h`. Default tables name a software-reset column, and section 6.4.8 says a software reset clears Inter_command, without an opcode. `00h` and `01h` are stored and do not reset. `MADCTL` still says a software reset leaves it unchanged (6.2.18), which the missing opcode never reaches.
- `MADCTL` bits match the ILI9341 places (6.2.18). Section 5.2 steps the column counter first in every mode, and `MV` exchanges the column and page pointers before `MX` and `MY` mirror them, using 239 as the last index on both axes. Section 6.2.23 steps the page first when B5 is set. The model follows 5.2. Section 5.2 wraps a write past the window. Section 6.2.23 ignores those pixels, and wraps when `WEMODE` is 1. `F6h` on this sheet (6.3.5) does not define `WEMODE`, so the model wraps, with 5.2.
- The power-on column end is `013Fh` (6.2.11, and the same bytes in 6.1). A hardware reset on that page sets it to `00EFh`. The page end is `00EFh` either way (6.2.12). A pixel past the 240 by 240 memory is dropped, rule `command`.
- `INVON` inverts every bit from the frame memory to the display (6.2.8). The flow chart on that page labels the command `INVOFF`, and the sentence is the one the model follows.
- `RAMWRC` (`3Ch`) is on the sheet (6.2.23). There is no `RAMRD`. Reads are `04h`, `09h`, `45h`, `DAh`, `DBh` and `DCh`.
- Sleep in keeps the memory and blanks the panel (6.2.3). Sleep in and sleep out each wait 5 ms before the next command, and each waits 120 ms after the other (6.2.3 and 6.2.4). No section gives those waits after `RESX` rises. The 10 us in section 4.1.11 is how long the interface waits while `RESX` is low. A command just after power-on does not break `timing`. One inside 5 ms of `SLPOUT` or `SLPIN` does, and still runs.
- Section 5.3.1 displays the square, including a dot at `(0, 0)`. The glass the model draws is the circle of diameter 240 about the centre of that square, so a corner is transparent. The sheet does not call the panel round. A glass whose width and height differ is refused, `netlist.value` rule `square` on `glass.height`, because that circle is about the glass centre.

An `ili9341` and a `gc9a01` have no `i`, `v`, or `p`, and drive no pin. `ratings` is the `st7789`'s.

### CST816

`kind` is `cst816`, a touch controller that is an I2C target at address 0x15. It is an active chip with no clock of its own. Pins are `VCC`, `GND`, `SCL`, `SDA`, `INT` and `RST`. Every pin is required. `SDA` and `INT` are open drain into `GND`, `low_drop` over `GND` behind `low_resistance`. `SCL` is an input. The part does not hold `SCL`, so a target that clock-stretches is not modelled, as [engine.md](engine.md#i2c-targets) says. The model answers while idle, and it answers on the first transfer after `RST` rises. Auto-sleep and the start-up time after reset are not modelled.

`packages/engine/tests/circuits/atmega-cst816` puts one on an ATmega328P at 3.3 V and 8 MHz. 2.2 kohm resistors pull `SDA` and `SCL` up to `VCC`, and the bus has no capacitance. 10 kohm pulls `INT` up. `RST` is tied to `VCC`. The part runs `packages/engine/tests/firmware/sketch/cst816.hex`, which reads register 0x02 for five bytes and prints the finger count, X and Y at 9600 baud, twice, 20 ms apart. The part is:

```json
{
  "name": "u2",
  "kind": "cst816",
  "pins": {
    "VCC": "vcc", "GND": "gnd", "SCL": "pc5", "SDA": "pc4", "INT": "pd2", "RST": "vcc"
  },
  "low_drop": { "value": 0.0, "unit": "V" },
  "low_resistance": { "value": 133.3, "unit": "ohm" },
  "input_threshold": {
    "low": { "value": 0.3, "unit": "1" },
    "high": { "value": 0.7, "unit": "1" }
  },
  "touches": [
    { "t_ps": 20000000000, "x": 291, "y": 69, "down": true },
    { "t_ps": 41000000000, "x": 16, "y": 32, "down": true }
  ]
}
```

`low_resistance` of 133.3 ohm is 0.4 V at 3 mA, a stated assumption for the open-drain low. `input_threshold` of 0.3 and 0.7 is a guess.

Registers `0x01` to `0x06`, `0xA7` and `0xED` follow Hynitron's "CST816S register declaration" and the open drivers. The chip id byte below is still from the open drivers, since the register list names `ChipID @0xA7` without its value.

- `0x01` is the gesture. It stays 0. The model has no gesture classifier.
- `0x02` is the finger count, 1 while the finger is down and 0 while it is up.
- `0x03` and `0x04` are X high and X low. `0x05` and `0x06` are Y high and Y low. Each coordinate is 12 bits, from 0 to 4095. The high register holds bits 11 to 8 in bits 3 to 0, and bits 7 to 4 stay 0. Event flags in those bits are not modelled.
- `0xA7` is the chip id, `0xB4`. That byte is a guess: it is the byte those drivers expect for a CST816S, and the register list does not state the value.
- `0xED` is `IrqPluseWidth`, the `INT` low-pulse width in 0.1 ms steps, range 1 to 200, default 10 (1 ms) (Hynitron "CST816S register declaration"). It reads `10` after power-on and after `RST` low, and reads back whatever byte a host wrote. When pulsing `INT`, values outside 1 to 200 clamp into that range (`0` gives 0.1 ms and values over 200 give 20 ms), since the register list does not say what they do.
- Every other register reads 0 until a host writes it.

The first data byte of a write sets the register pointer. Each later write byte stores at the pointer and then advances it by one, wrapping at 256. Each read byte returns the pointer and then advances it the same way. The advance is inferred from the burst those drivers read. A touch writes `0x01` to `0x06` and leaves the pointer. A finger up keeps the last X and Y and sets the finger count to 0. A host write can overwrite any of those bytes. `RST` low restores the chip id and `0xED` (to 10) and clears the rest on that edge, and drops a touch that arrives while it is held. `INT` releases 1 ps later. `SDA` releases 300 ns later, whatever `SCL` reads. `INT` is released at rest. Each touch drives it low for `IrqPluseWidth` (`0xED`) times 0.1 ms (1 ms by default), starting 1 ps after the touch. A second touch during the pulse extends the one release.

`touches` may be absent. Each event is one point, after t = 0 and at least 2000 ps after the previous event. `x` and `y` are integers from 0 to 4095. A point equal to the previous one is still an event. A session appends to this array the way it appends a serial send, as [engine.md](engine.md#sessions) says.

| Field | Unit | Rule |
| --- | --- | --- |
| `low_resistance` | `ohm` | the resistor's |
| `low_drop` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `touches[].x`, `touches[].y` | | from 0 to 4095, else rule `span` |
| `touches[].t_ps` | `ps` | the schedule rules, on field `touches` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`. A touch at t = 0, a touch that is not after the previous one, and a touch less than 2000 ps after it are `netlist.schedule`, as [diagnostics.md](diagnostics.md#netlistschedule) says.

A `cst816` has no `ratings` object and no `i`, `v`, or `p`. Its logic signals are `SCL`, `SDA`, `INT` and `RST`. It joins `SDA` to `GND` and `INT` to `GND` through the stage its drive stamps. `SCL`, `RST` and `VCC` draw no current, so each needs another DC path.

### CST9217

`kind` is `cst9217`, a Hynitron touch controller for one finger on a round glass of 466 by 466 points. It is an I2C target at address 0x5A. Its pins, its fields, its open-drain `SDA` and `INT` and its logic signals are those of a [`cst816`](#cst816), and so is its `touches` list, except that `x` and `y` run from 0 to 465, else rule `span`.

Hynitron's CST9217 datasheet V1.0, in Chinese, gives the address, the supply, the scan rate, the start and the pull-up on `RST`. It has no register and no command. For those the model answers what the public drivers ask for: SensorLib's, Waveshare's on Espressif's `esp_lcd_touch`, Espressif's own for the CST9220, ESPHome's, NuttX's and Hynitron's Linux driver. The CST3240 Application Manual 1.0 and the datasheets of the CST3240 and the CST328 describe sister chips with the same commands and report, and fill some gaps. `packages/engine/src/device/cst816/cst9217.rs` names each source and its commit. `packages/engine/tests/circuit/runs/cst9217.rs` runs a sketch on SensorLib and one on `esp_lcd_touch` beside it.

A transfer starts with a register address of two bytes, high first. Each byte read moves the address on by one.

- `D101h`, `D109h` and `D11Eh` are commands, written as an address alone, and set the information mode, the normal mode and the mode SensorLib passes through on its way to sleep. Bytes after a command are ignored. `0003h` reads the low byte of the last one, and 0 after a reset.
- `D1F8h` holds the glass size, X then Y. `D1FCh` holds the check code `CACA4E20h`, `D204h` a project number and the chip type `9217h`, and `D208h` the firmware's version and checksum. Every number is low byte first. They read in the information mode alone.
- `D000h` holds the report in seven bytes: the event, 6 for a finger that is down and 0 for one that left, X and Y bits 11 to 4, bits 3 to 0 of both, 0, the count 1, and `ABh`. Before the first touch it is zeros and `ABh`. The bytes from there to `D01Dh` read 0.
- A write of `ABh` to `D000h` says the host has read the report. The first byte reads `ABh` from then until the next report. Drivers that send it take that as no finger, so a sketch that asks more often than the chip scans sees the finger come and go.
- `D105h` puts it to sleep. It then scans nothing, leaves `INT` released and takes `D109h` alone, with no acknowledge for any other byte. `D109h` wakes it, and it scans from then on. `RST` low or a lost supply ends the sleep too.

The chip scans the glass every 10 ms. Each scan that finds the finger down makes a report and pulls `INT` low 1 ps later, for 1 ms (an estimate, taken from the sister CST816S's default `IrqPluseWidth`). The first scan after a lift makes one more, with the last point. A press that comes and goes between two scans is missed.

`RST` low or a lost supply clears everything and releases `INT`. The chip answers on I2C 25 ms after `RST` rises or the supply is there. At 100 ms it pulls `INT` low once, with or without a finger, and scans from then on. So a sketch that reads when `INT` falls learns of a finger that lifted during the reset, and a finger that stayed on the glass is found again. The part runs once `VCC` is 2.8 V over `GND`, and stops below 2.52 V. `RST` has a pull-up of 50 kohm to `VCC` and may be left open.

These are estimates, to check on a real chip:

- The 25 ms until it answers, which is the CST3240 manual's. SensorLib and ESPHome need an answer 30 ms after a reset. The datasheet gives the 100 ms alone.
- The 2.52 V it stops at, and the 50 kohm on `RST`. The datasheet names both and gives no value.
- The width of the `INT` pulse, and that `INT` is open drain. Neither driver turns on a pull-up for it, so a scene needs one.
- The project number, the version and the checksum, which a driver only prints, and `0003h` after a reset.
- What `ABh` does, and that reports go on without it. The drivers disagree. NuttX's and Espressif's say reports stop without it, ESPHome's says it gives invalid reports during a long press, and ESPHome's and Waveshare's never send it.
- That a report which lands between a read and its `ABh` stays unread, also with the same bytes, and that a read gives the report it began on.
- That `D109h` ends sleep, with no call on `INT`. The datasheet says a wake command or a reset does, and does not name the command. Espressif's driver sends `D109h` to a CST9220. SensorLib's and Hynitron's reset the chip.

A second finger, buttons, gestures, the slower scan of a chip nobody touches, the raw and factory modes and the bootloader are not modelled. A command, a read or a write outside the list above does nothing and reads 0, with one [`chip.unmodeled_feature`](diagnostics.md#chipunmodeled_feature) warning, feature `touch_access`. The part draws no current from `VCC` but what `RST` pulls. The datasheet's `RC` filter on `RST` is left out, so the shortest low resets the chip.

A part file cannot name this kind yet.

### SSD1306

`kind` is `ssd1306`, the controller of a 128 by 64 monochrome OLED panel on I2C. It is an active chip with no clock of its own, and an I2C target at `address`, 0x3C or 0x3D, the two addresses `SA0` selects. Pins are `VDD`, `VSS`, `SCL`, `SDA` and `RES`. Every pin is required. `SDA` is open drain into `VSS`, `low_drop` over `VSS` behind `low_resistance`. `SCL` and `RES` are inputs, and the part holds neither, as [engine.md](engine.md#i2c-targets) says. `RES` reads high above `input_threshold.high` times `V(VDD) - V(VSS)` over `VSS`, and low at or below `input_threshold.low` times it, and so do `SCL` and `SDA`.

`blocks/nano-oled` puts one, inside the `oled-ssd1306-128x64` module, on a Nano that runs Adafruit SSD1306 2.5.17. The panel part the module's part writes is:

```json
{
  "name": "oled__display",
  "kind": "ssd1306",
  "pins": { "VDD": "v3v3", "VSS": "gnd", "SCL": "scl", "SDA": "sda", "RES": "res" },
  "address": 60,
  "low_drop": { "value": 0.0, "unit": "V" },
  "low_resistance": { "value": 133.333, "unit": "ohm" },
  "input_threshold": {
    "low": { "value": 0.2, "unit": "1" },
    "high": { "value": 0.8, "unit": "1" }
  },
  "draw": {
    "sleep_current": { "value": 1e-6, "unit": "A" },
    "logic_current": { "value": 0.00018, "unit": "A" },
    "half_lit_current": { "value": 0.0173, "unit": "A" },
    "all_lit_current": { "value": 0.0231, "unit": "A" },
    "holds_above": { "value": 1.65, "unit": "V" }
  }
}
```

`low_resistance` of 133.333 ohm is the I2C bus's 0.4 V at 3 mA. `input_threshold` of 0.2 and 0.8 is the datasheet's input low and high voltage over `VDD`. `draw` is UG-2864HSWEG01 section 3.2: 1 uA asleep, 180 uA of logic, and the charge pump's VBAT current of 17.3 mA with half the display area on and 23.1 mA with all of it, held above the 1.65 V logic minimum.

The model is the controller's I2C command set and its 1024-byte GDDRAM, page `p` of 8 rows at bytes `128p` to `128p + 127`, bit 0 the page's top row.

- A write transfer starts with a control byte. Bit 7 is Co and bit 6 is D/C#. With Co clear every byte to the STOP is a command byte, or a data byte with D/C# set. With Co set one byte follows, and then another control byte. A control byte with any of its low six bits set still counts, rule `command`.
- A command takes its parameter bytes from the command stream, across transfers. Adafruit SSD1306 sends some parameters in a transfer of their own, so a STOP leaves a command waiting for its parameters.
- A data byte writes the GDDRAM at the address pointer, the column and the page. With segment remap, `A1h`, column `c` writes byte `127 - c` of its page, so the remap is in the GDDRAM, as the datasheet has it. The pointer then moves by the addressing mode, `20h`. Page mode, the reset mode, moves along the page and wraps to the column `00h` to `0Fh` and `10h` to `17h` set, on the same page. Horizontal mode moves along the column window `21h` sets, then to the next page of the page window `22h` sets, then back to the window's first page. Vertical mode moves down the page window, then to the next column. `21h` and `22h` also move the pointer to the window's start. `B0h` to `B7h` set the page. A run of data bytes is one row of `traces/display.csv` when the next command, START or STOP closes it, with the window it began in, as [run-folder.md](run-folder.md#traces) says.
- `AEh` and `AFh` clear and set the display flag. `A6h` and `A7h` clear and set the inverted flag. `A4h` and `A5h`, entire display on, `40h` to `7Fh`, the display start line, `81h`, contrast, `8Dh`, the charge pump, `A8h`, the multiplex ratio, `D3h`, the display offset, `C0h` and `C8h`, the COM scan direction, and `DAh`, the COM pins configuration, set the panel's settings of those names. [run-folder.md](run-folder.md#what-the-glass-shows) says how each moves what the glass shows.
- `D5h`, `D9h` and `DBh`, the clock, the precharge and the VCOMH level, are stored and change nothing. `registers` in the panel state is how many of the three took a write. `E3h` is a no-op, and so is `2Eh`, deactivate scroll.
- The scroll commands, `26h`, `27h`, `29h`, `2Ah`, `2Fh` and `A3h`, take their parameters and change nothing, feature `scroll`. A read transfer is answered with 0xFF bytes, feature `read`, since the model has no status byte. Addressing mode 3, a multiplex ratio below 15 and every command the datasheet does not list change nothing, rule `command`.
- `RES` low resets every register, drops a waiting command and an open run with no row, and keeps the GDDRAM, as the datasheet says. The reset values are display off, contrast 0x7F, page mode, column window 0 to 127, page window 0 to 7, multiplex ratio 63, COM pins 0x12 and the charge pump off, 0x10. The GDDRAM is all zero bytes at power-on.
- The controller starts once `V(VDD) - V(VSS)` rises to 1.65 V, Table 12-1's logic minimum, and stops once it falls below 1.485 V. The sheet gives no falling threshold, so the 10 % band is a guess. Stopped, the bus sees no ACK, the glass is dark and the GDDRAM is lost. Starting again resets the controller: the registers take the values above and the GDDRAM stays empty, which is what the static RAM holds with its supply gone. There is no upper bound. Table 12-1's recommended maximum is 3.3 V and Table 11-1's absolute maximum is 4.0 V. The module's regulator, from 5 V, sits a few millivolts over the first, and the controller runs there, as those modules do. Over 4.0 V the controller keeps answering and drawing, the way a real part mostly does past its ratings. With `ratings`, `VDD` over `supply_voltage` or below `-rail_margin`, and `SCL`, `SDA` or `RES` outside `-rail_margin` to `VDD + rail_margin`, warn `rating.voltage`. The panel's `VCC` is 7 V to 15 V in Table 12-1. The charge pump makes it, section 8.10, and the glass stays dark unless the pump is on, so a controller below the minimum lights nothing. `packages/engine/tests/circuit/runs/ssd1306.rs` runs `packages/engine/tests/firmware/sketch/ssd1306_power.hex` across that minimum. The module's VCC source is 0 V until 40 ms, the controller does not acknowledge, and the frame stays empty. After VCC steps to 5 V the regulator is over the minimum, the address is acknowledged and `begin` prints `BEGIN 1`. The same file runs `blocks/nano-oled/build/hello.ino.hex` with `VDD` on 5 V: every address is acknowledged and the frame is drawn.
- The controller waits for nothing. The 100 ms a real panel needs after the charge pump turns on is not kept.

A command that breaks a rule is the warning `chip.protocol`, and a feature named above the warning `chip.unmodeled_feature`, each once at its first time. [diagnostics.md](diagnostics.md) has both.

| Field | Unit | Rule |
| --- | --- | --- |
| `address` | | 0x3C or 0x3D, else rule `unsupported` |
| `low_resistance` | `ohm` | the resistor's |
| `low_drop` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `draw.sleep_current`, `draw.logic_current`, `draw.half_lit_current`, `draw.all_lit_current` | `A` | at least 0, else rule `non_negative` |
| `draw.holds_above` | `V` | greater than 0, else rule `positive` |
| `ratings.rail_margin`, `ratings.supply_voltage` | `V` | optional `ratings` object; each greater than 0 or `null` |
| `ratings.pin_current`, `ratings.supply_current` | `A` | optional, each a rating as [Ratings](#ratings) says; absent or `null` leaves it unrated |
| `draw.off`, `draw.light_sleep`, `draw.deep_sleep`, `draw.wifi_rx`, `draw.wifi_tx.dsss`, `draw.wifi_tx.ofdm`, `draw.wifi_tx.ht`, and `idle`, `one_core` and `two_cores` of each of `draw.cpu.mhz_40`, `draw.cpu.mhz_80`, `draw.cpu.mhz_160` and `draw.cpu.mhz_240` | `A` | optional `draw` object, with every key but `deep_sleep`, which is `light_sleep` where a part leaves it out; each greater than 0 |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`.

`draw` is optional, and all five of its keys are required when it is there. With it, the panel draws a current from `VDD` into `VSS`, its logic and its charge pump together, since the modules tie `VBAT` to `VDD`. With the display off, `RES` low, or the controller stopped it is `sleep_current`. With the display on it is `logic_current`, and while the charge pump is on, `8Dh` bit 2, it adds the pump's current for the pixels the glass lights: the line through `half_lit_current` at half of them and `all_lit_current` at all of them, at no less than 0. The panel part's line gives 11.5 mA with none lit, where the sheet gives no figure. The lit pixels are the ones [run-folder.md](run-folder.md#what-the-glass-shows) draws with the display on, counted at each STOP and at each power or `RES` change, so a frame changes the draw a transfer at a time. The draw holds while `V(VDD) - V(VSS)` is at least `holds_above`, fades below it as a `ws2812`'s does, and takes effect 1 ps after the call that changed it. Without `draw` the panel draws nothing. `runs::ssd1306::opening_the_vcc_wire_under_a_lit_panel_drops_its_rail_and_darkens_the_glass` opens a switch in the module's VCC wire at 200 ms under the Block's frame. The regulator held 3.3 V, and the lit panel drains C6, C7 and C8 under 1.65 V within a millisecond, so the GDDRAM is lost and the glass stays dark. The Nano's 35.7 kohm pull-ups then charge the 3.3 V rail through the module's 4.7 kohm with the controller asleep, at about 15 uA a line, so it acknowledges its address again with an empty, dark glass.

An `ssd1306` has no `i`, `v`, or `p`. Its `ratings` object is optional, with `rail_margin` and `supply_voltage`. Its logic signals are `SCL`, `SDA` and `RES`. It joins `SDA` to `VSS` through the stage its drive stamps. `SCL` and `RES` draw no current, so each needs another DC path, and so does `VDD`, whose draw is a current.

### SH1106

`kind` is `sh1106`, the controller of a 132 by 64 monochrome OLED that many 1.3 inch 128 by 64 modules carry in place of an SSD1306. It takes an `ssd1306`'s pins and fields under the same rules, and runs the same bus, power, reset and draw as [SSD1306](#ssd1306) says, with the differences below. Each cites Sino Wealth SH1106 V2.3 (https://www.crystalfontz.com/controllers/uploaded/SH1106-Revision_2.3.pdf). Its addresses are 0x3C and 0x3D, page 13, and its logic minimum is `VDD1`'s 1.65 V, page 35, the SSD1306's.

The model is the controller's I2C command set and its 1056-byte display RAM, page `p` of 8 rows at bytes `132p` to `132p + 131`, bit 0 the page's top row.

- The control byte is the SSD1306's, page 13.
- Addressing is page addressing alone. `00h` to `0Fh` set the column's low four bits and `10h` to `1Fh` its high four, and `B0h` to `B7h` the page. A data byte writes the column, with segment remap, `A1h`, at segment `131 - c`, Table 7 on page 15. The column then moves on to 131 and stays there, and the page does not change, page 19. A column past 131, which `10h` to `1Fh` can set, has no RAM: the byte is lost, rule `command`. `E0h` saves the column and `EEh` returns the counter to it, pages 28 and 29.
- `ADh` takes one byte, `8Bh` to turn the DC-DC converter on with the display and `8Ah` to keep it off, page 22. Another byte breaks rule `command` and changes nothing. `dc_dc` in the panel state is that byte. With it off and the display on, Table 8 asks for an outside `VPP`, which the module does not have, so the glass is dark, as an `ssd1306`'s is with its charge pump off. The draw adds the pump's current only while it is on.
- `30h` to `33h`, the pump's voltage, and `D5h`, `D9h` and `DBh` are stored and change nothing. `registers` in the panel state is how many of those four took a write. `E3h` is a no-op.
- `A8h` takes any multiplex ratio from 1 to 64, page 22. `C0h` to `CFh` set the COM scan by bit 3, page 24. `DAh` keeps bit 4, sequential or alternative, page 26. The other commands an `ssd1306` runs with the same codes, `40h` to `7Fh`, `81h`, `A0h`, `A1h`, `A4h` to `A7h`, `AEh`, `AFh` and `D3h`, run the same way.
- The sheet's table ends "Do not use any other command", page 31. So every other byte is an unknown command, rule `command`, that takes no parameters. That includes an SSD1306's `21h`, `22h` and scroll commands, and the bytes an SSD1306 would take as their parameters run as commands of their own, as they do on the chip: `21h 00h 7Fh` sets the start line to 63. `20h`, `8Dh` and `2Eh` are not in the table either, but they pass with no warning and change nothing, because Adafruit SH110X and U8g2 send them to every SH1106 and real modules run. They take no parameters too, so `8Dh 14h` sets the column's high four bits to 4.
- A read transfer is answered with 0xFF bytes, feature `read`.
- The reset values are display off, contrast 0x80, multiplex ratio 63, COM pins 0x12, DC-DC on, 0x8B, column 0 and page 0, pages 18, 30 and 31.

The glass shows segments 2 to 129, as [run-folder.md](run-folder.md#what-the-glass-shows) says, so a frame an SSD1306 driver writes from column 0 leaves the glass's two right columns dark and the picture two pixels left. A driver for this panel starts each page at column 2: U8g2's `sh1106_128x64_noname` sets `default_x_offset` to 2, and Adafruit SH110X 2.1.15 writes from `_page_start_offset`, 2 on an SH1106G. Neither library's init keeps to the table. Adafruit SH110X's sends `20h 10h`, and U8g2's sends the SSD1306's, with `8Dh 14h`, `20h 00h` and `2Eh`. Those three pass quietly, and the bytes after them only move the column, which both libraries set again before each page. An SSD1306 driver's init passes the same way, but its frame starts with `22h 00h FFh 21h 00h 7Fh`, which warns, rule `command`, and puts the whole frame on page 0.

`packages/engine/tests/circuits/atmega-sh1106` puts one on a 3.3 V rail, with 4.7 kohm pull-ups to that rail on `SCL`, `SDA` and `RES`, beside an ATmega328P at 5 V that runs `packages/engine/tests/firmware/sketch/sh1106_frame.hex`. The sketch sends a stock init at 400 kHz, then fills the glass page by page from the column its D2 strap picks, column 2 in the example, and prints `DONE`. `runs::sh1106` checks that the frame fills the glass from column 2 and leaves its two right columns dark from column 0.

### HD44780

`kind` is `hd44780`, a 16 by 2 character LCD module (Hitachi HD44780U, ADE-207-272) on the controller's own parallel bus. It is an active chip with no clock of its own. Pins are the module's 16, `VSS`, `VDD`, `V0`, `RS`, `RW`, `E`, `D0` to `D7`, `A` and `K`, each required. It runs the same controller as an `hd44780_i2c`, so the power-on state, the reset wait and busy time, the commands, the reads and rule `font` are the ones [HD44780 I2C](#hd44780-i2c) lists. `bus_width` never fires, since all eight data lines reach the controller.

- An `E` rise then fall is one bus cycle. A write (`RW` low) latches `RS` and the data on the fall: `D4` to `D7` in 4-bit mode, one nibble a cycle, and all eight lines in 8-bit mode. A read (`RW` high) drives the busy flag and address counter, or the data, on `D4` to `D7` in 4-bit mode and on all eight in 8-bit mode, from `tDDR` after the rise to `tDHR` after the fall. A fall with no rise since power-on, as when a sketch first drives a floating `E`, is not a cycle, and neither is `RS` moving under such an `E`. While nothing drives `E`, as when the board in charge is held in reset, `E` keeps the level it last had, whatever voltage its net drifts to, so the lines its pull-ups raise make no cycle and break no timing.
- Each cycle checks the bus timing table for the supply, p. 52 from 4.5 V and p. 49 below. A cycle that breaks one still runs and warns `chip.protocol`: rule `enable_cycle` for a rise sooner than `tcycE` after the last, `enable_width` for a high shorter than `PWEH`, `setup` for `RS` or `RW` moving less than `tAS` before the rise or a write's data less than `tDSW` before the fall, and `hold` for `RS` or `RW` moving less than `tAH` after the fall or while `E` is high, or a write's data less than `tH` after the fall. Rise and fall times are not checked.
- `D0` to `D7`, `RS` and `RW` each pull up to `VDD` through `pull_up`, so a line a 4-bit circuit leaves open reads high. `D0` to `D7` drive a read through `output`. The bus reads through `input_threshold`, fractions of `V(VDD) - V(VSS)`.
- The controller starts once `V(VDD) - V(VSS)` rises to 2.7 V, and stops once it falls below 2.4 V. Stopped, the part drives nothing, draws nothing, and loses its RAM and registers. After a start [its supply could not carry](engine.md#active-chips), as behind an open switch, it draws `logic_current` while stopped too. The sheet gives no falling threshold, so the 2.4 V is a guess, and the band between keeps a supply that its own load pulls down from switching the part on and off. A bus cycle whose `E` rises with `V(VDD) - V(VSS)` under `operating_voltage`, the module's minimum operating supply, runs as the controller runs at that supply and warns `chip.supply_low`, work `bus_cycle`. Under 2.7 V, where the controller is off and sees no cycle, a part with `ratings` warns [`rating.supply_low`](diagnostics.md#ratingsupply_low).
- The backlight is lit while `V(A) - V(K)` is at least `backlight_voltage`, the backlight LED's lit current, whatever `VDD`. The glass shows text only while the controller runs, the backlight is lit and `V(VDD) - V(V0)` is at least `lcd_voltage`. With the display on and `V(VDD) - V(V0)` under `lcd_voltage` it warns `chip.protocol` rule `contrast`. When a potentiometer between `V0` and `VSS` sets that voltage, nothing else holds `V0`, and `V(VDD) - V(VSS)` is then high enough that the knob at its end reaches `lcd_voltage`, the rule is `contrast_knob`, a line to check on the bench that fails no test, since turning the knob brings the text back. The end keeps 1% of the track, and the resistors on `V0` pull against it, so with the catalog module's own 10 kohm a 10 kohm knob needs 3.03 V and a 100 kohm one 3.3 V. On a lower supply no turn helps and the rule is `contrast`. That waits until the supply has held within 0.1% for 10 ms, and its time is still the first moment, so a supply that climbs or falls past such a level is not judged by it. `V0` and `A` to `K` draw nothing here. The module's own parts carry those currents.
- `draw` draws `logic_current` from `VDD` into `VSS` while the controller runs, held above `holds_above`.

| Field | Unit | Rule |
| --- | --- | --- |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `output.high_resistance`, `output.low_resistance`, `pull_up` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `lcd_voltage`, `backlight_voltage`, `operating_voltage` | `V` | greater than 0, else rule `positive` |
| `draw.logic_current` | `A` | at least 0, else rule `non_negative` |
| `draw.holds_above` | `V` | greater than 0, else rule `positive` |
| `ratings.rail_margin`, `ratings.supply_voltage` | `V` | optional `ratings` object; each greater than 0 or `null` |

An `hd44780` has no `i`, `v`, or `p`. Its `ratings` object is optional, with `rail_margin` and `supply_voltage`. Its logic signals are `RS`, `RW`, `E` and `D0` to `D7`. Each data line joins `VDD` and `VSS` through its stages, and `RS` and `RW` join `VDD` through their pull-ups. `E` draws no current, so it needs another DC path.

### HD44780 I2C

`kind` is `hd44780_i2c`, a 16 by 2 character LCD (Hitachi HD44780U, ADE-207-272) driven through a PCF8574 or PCF8574A I2C backpack. It is an active chip with no clock of its own, and an I2C target at `address`, 0x20 to 0x27 for a PCF8574 or 0x38 to 0x3F for a PCF8574A. Pins are `VCC`, `GND`, `SCL` and `SDA`, each required. `SDA` is open drain into `GND`, `low_drop` over `GND` behind `low_resistance`. `SCL` is an input, held by neither.

The PCF8574 is an 8-bit quasi-bidirectional port: I2C writes set the port latch, and I2C reads return the port pins (`P0 = RS`, `P1 = RW`, `P2 = E`, `P3 = backlight`, `P4..P7 = D4..D7`). `P3` always reads low, since the base of the backlight's NPN transistor pulls the port's weak high down. The hd44780 library's automatic setup finds the backlight's polarity by that low. On each falling edge of `E`, the HD44780U executes the 4-bit write (when `RW = 0`) or completes the nibble read (when `RW = 1`):

- Power-on state (ADE-207-272 p. 23, Figs. 23–24 pp. 45–46): 8-bit interface, 1-line, 5x8 font, display off, cursor off, blink off, increment mode, no shift, DDRAM filled with `0x20`, CGRAM zeroed. The power-on reset wait lasts 15 ms after `VCC` reaches 4.5 V, or 40 ms after `VCC` reaches 2.7 V when `VCC` stays below 4.5 V. The internal reset holds the busy flag for 10 ms after `VCC` reaches 4.5 V (p. 23), and a command or data write inside that time is dropped and warns `chip.protocol` rule `init_busy`. Below 4.5 V the sheet gives no busy time, so a write inside the 40 ms wait is dropped and warns `init_busy`. A write after the busy time and before the wait elapses runs and warns `init_wait`.
- 8-bit-to-4-bit init sequence (ADE-207-272 Fig. 24): function-set nibbles `0x3` keep 8-bit mode; `0x2` switches to 4-bit mode, after which two nibbles (high then low) assemble each command or data byte. Any other command or data write sent in 8-bit mode, or a 4-bit function set with `DL = 1`, stops loudly with rule `bus_width`. A read in 8-bit mode returns the byte's high half on `D4..D7`. Selecting one line of the 5x10 font (`N = 0`, `F = 1`) stops loudly with rule `font`. With two lines `F` is don't care (Table 8).
- With blink on (`B = 1`) and the display on, the character at the cursor switches between all its dots and itself every 409.6 ms at an `fOSC` of 250 kHz (p. 26), which at the 270 kHz the busy times assume is 379.26 ms. The blink counter runs from power-on, so the switches fall on whole multiples of that from the time `VCC` reached 2.7 V.
- Supported commands: clear display (`0x01`, 1.52 ms busy), return home (`0x02`, 1.52 ms busy), entry mode set (`0x04..0x07`, 37 us), display on/off/cursor/blink (`0x08..0x0F`, 37 us), cursor/display shift (`0x10..0x1F`, 37 us), function set (`0x20..0x3F`, 37 us), set CGRAM address (`0x40..0x7F`, 37 us), set DDRAM address (`0x80..0xFF`, 37 us), and data writes to DDRAM (row 0 at `0x00..0x27`, row 1 at `0x40..0x67`) and CGRAM (64 bytes, 8 custom 5x8 characters). Commands and data writes arriving while busy are dropped as on the chip.
- Reads with `RW = 1` and `E` high return the busy flag and 7-bit address counter (`RS = 0`) or DDRAM/CGRAM data (`RS = 1`) high nibble first, then low nibble, advancing the address counter on the low nibble.
- The part starts once `V(VCC) - V(GND)` rises to 2.7 V and stops once it falls below 2.4 V, as an [HD44780](#hd44780) does. Stopped, the PCF8574 does not acknowledge, the glass is dark, and DDRAM, CGRAM and registers are lost. It still draws what it draws on powering up, faded below `holds_above`, so a supply too weak for it settles below 2.7 V and warns [`rating.supply_low`](diagnostics.md#ratingsupply_low).
- `backlight_jumper` (optional boolean, default `true`) models the physical 2-pin jumper on the backpack; when `false`, the backlight stays off regardless of `P3`. `draw` (optional) draws `logic_current` plus `backlight_current` (when the backlight is lit) from `VCC` to `GND`, held above `holds_above`.

| Field | Unit | Rule |
| --- | --- | --- |
| `address` | | 0x20 to 0x27 or 0x38 to 0x3F, else rule `unsupported` |
| `backlight_jumper` | | optional boolean, default `true` |
| `low_resistance` | `ohm` | the resistor's |
| `low_drop` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `draw.logic_current`, `draw.backlight_current` | `A` | at least 0, else rule `non_negative` |
| `draw.holds_above` | `V` | greater than 0, else rule `positive` |
| `ratings.rail_margin`, `ratings.supply_voltage` | `V` | optional `ratings` object; each greater than 0 or `null` |

An `hd44780_i2c` has no `i`, `v`, or `p`. Its `ratings` object is optional, with `rail_margin` and `supply_voltage`. Its logic signals are `SCL` and `SDA`.

### WS2812

`kind` is `ws2812`, a chain of addressable LEDs on one data pin. It is an active chip with no clock of its own. It watches `DIN` and takes the `Pulses` records on that net, as [engine.md](engine.md#records) says. Pins are `VCC`, `GND` and `DIN`, each required, and `DOUT`, which a part wires exactly when it gives `dout`. Each LED takes the next 24 bits. Without `dout` the bits past the last LED are discarded, and with it they go on through `DOUT`. Green is the first byte, then red, then blue, most significant bit first. A low longer than the reset latches the colours into `observations.json` and `traces/leds.csv`.

`leds` may be absent. It is then 13. An integer from 0 to 65535 outside 1 to 1024 is `netlist.value` with rule `leds`, and its message prints the count as an integer. Any other number, a negative, a fraction, `13.0`, or one above 65535, is `netlist.syntax`.

T1H is the Worldsemi WS2812E-1313 datasheet's, V1.1, page 3: a high of 580 ns to 1 µs is a 1. FastLED's `WS2812BV5` rounds to 575 ns on an ESP32 and stays out, since measured WS2812D pixels read up to 600 ns as a 0. T0H, a 0, is 150 ns to 430 ns for every pixel. That page gives 220 ns to 380 ns and the SK68XXMINI-HS sheet 200 ns to 400 ns, but stock libraries send 200 ns and 400 ns, and a wire's capacitance moves both. 150 ns is the lowest a pixel's sheet allows, the SK6812's, Rev. 01. 430 ns is under 440 ns, [the shortest high measured](https://cpldcpu.com/2016/03/09/the-sk6812-another-intelligent-rgb-led/) to read as a 1, on an SK6812. A high outside a pixel's own sheet but inside these windows gives no warning, and the part's card says so. Each end is included. A low up to 280 µs ends the bit, however short or long. The same page gives T0L and T1L as 580 ns to 1 µs and a bit of at least 1.25 µs, and the WS2812E 5050 datasheet, V1.0, page 3, gives T1L as 220 ns to 420 ns. The chain checks no low against either, so a train timed to either sheet decodes, the 300 ns high and 900 ns low of an RMT 0 and its 900 ns high and 300 ns low 1 among them, and Arduino `rgbLedWrite`'s 400 ns high and 800 ns low 0 and its 800 ns high and 400 ns low 1. RES is a low longer than 280 µs, and it latches. The table gives ">280µs", so a low of exactly 280 µs is no reset and the chain latches at the fall plus 280 µs plus 1 ps. A high outside both windows drops that bit, and the first drop is `chip.protocol` rule `bit`. What the floating wire still holds when the pin begins to pull it low starts no high. A pin that turns on high starts a real one.

With `dout`, once every LED holds its 24 bits, each high on `DIN` goes on to `DOUT` `dout.delay` later, its rise and its fall alike, until the chain latches. `DOUT` is low before that and after the latch. It drives high through `dout.output.high_drop` under `VCC` behind `dout.output.high_resistance`, and low through `dout.output.low_drop` over `GND` behind `dout.output.low_resistance`, as an NE555's OUT does. The SK6812MINI-HS datasheet, Rev. 04, section 11, gives the delay from `DIN` to `DOUT` as at most 500 ns, rise and fall alike, and gives no output widths, so `DOUT` passes each high as long as it came. A second chain whose `DIN` is that net takes those bits as it would from a chip, so parts chained one after the other each take their own 24 bits. When `DOUT`'s line goes only to the next chain's `DIN`, straight or through resistors in series, whole frames go on as `Pulses` records with the same delay, whichever chip sends the first, and `DOUT` stays low, as [engine.md](engine.md#pulse-targets) says. So the voltage and the logic level of that line show no bits, and `link.csv` and the colours do. At most 8 `DOUT` edges are due at once. The datasheet's times queue 2, and a line that changes faster drops the newest high whole.

The same sheet, page 2, gives `VIH` as at least 0.7 VDD and `VIL` as at most 0.7 V, both at VDD 5 V. `VIL` is a voltage there, not a fraction of the supply. The example's `input_threshold.low` is that 0.7 V over 5 V, 0.14 of the supply, so it holds at 5 V.

`packages/engine/tests/circuits/atmega-ws2812` puts 13 LEDs on an ATmega328P at 5 V and 16 MHz. `PB0` drives `DIN` through 100 ohm, and 10 kohm pulls `DIN` down, so the pin is low until the sketch raises it. The sketch is `packages/engine/tests/firmware/sketch/ws2812.hex`. A 0 is high for 5 cycles and low for 15, and a 1 is high for 10 and low for 10. LED `i` is green `i`, red `i + 16` and blue `i + 32`. After the frame the pin stays low for 300 µs, which is the reset. `packages/engine/tests/circuits/ws2812-replay` sends that same frame as one `Pulses` record. The part is:

```json
{
  "name": "ring",
  "kind": "ws2812",
  "pins": { "VCC": "vcc", "GND": "gnd", "DIN": "din" },
  "leds": 13,
  "input_threshold": {
    "low": {
      "value": 0.14, "unit": "1"
    },
    "high": {
      "value": 0.7, "unit": "1"
    }
  }
}
```

| Field | Unit | Rule |
| --- | --- | --- |
| `leds` | count | an integer from 1 to 1024. 0 to 65535 outside that is rule `leds`, and any other number is `netlist.syntax`. Absent means 13 |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `min_supply` | `V` | greater than 0, else rule `positive`. Absent runs at any supply |
| `dout.output.high_drop`, `dout.output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `dout.output.high_resistance`, `dout.output.low_resistance` | `ohm` | the resistor's |
| `dout.delay` | `ps` | an integer from 1 to 1000000. 0 is rule `positive`, and above 1000000, T1H's longest high, is rule `delay` |
| `draw.channel_current`, `draw.idle_current` | `A` | at least 0, else rule `non_negative` |
| `draw.holds_above` | `V` | greater than 0, else rule `positive` |
| `ratings.rail_margin`, `ratings.supply_voltage` | `V` | optional `ratings` object; each greater than 0 or `null` |

`dout` may be absent, and the chain then has no `DOUT`. `dout` without a `DOUT` pin, or a `DOUT` pin without `dout`, is `netlist.pins`. A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`. `min_supply` is optional; when given, the chain powers up once `V(VCC) - V(GND)` rises to it and powers down once it falls below 90% of it. Powered down, the chain ignores `DIN`, clears to off (leaving only the faded idle draw, 0 A at 0 V) and releases `DOUT`, and it picks up again from the next full frame once powered up. Neither sheet gives a power-on reset, so the 90% is a guess.

A `ws2812` has no `i`, `v`, or `p`. Its `ratings` object is optional, with `rail_margin` on `DIN` and `supply_voltage` on `VCC`. Its logic signal is `DIN`. It joins `DOUT` to `VCC` and to `GND` through the stage its drive stamps, and no other pins, so `VCC`, `GND` and `DIN` each need another DC path.

`draw` is optional, and all three of its keys are required when it is there. With it, the chain draws a current from `VCC` into `GND`: each LED's `idle_current` at every colour, black included, plus `channel_current` times each latched channel over 255. The pixel's PWM is far faster than any rating's time constant, so the draw is that average. It holds while `V(VCC) - V(GND)` is at least `holds_above`. Below that it fades as `3 x^2 - 2 x^3` of it, with `x` the supply over `holds_above`, to none at 0 V, so a chain behind a resistor settles where the resistor feeds it and never pulls `VCC` below `GND`. The current and its slope are stamped at each Newton iterate. A latch takes effect 1 ps after it, at a stop that takes a restart. Without `draw` the chain draws nothing.

```json
"draw": {
  "channel_current": { "value": 0.012, "unit": "A" },
  "idle_current": { "value": 0.001, "unit": "A" },
  "holds_above": { "value": 3.7, "unit": "V" }
}
```

### DHT22

`kind` is `dht22`, a DHT22 temperature and humidity sensor, also sold as the AM2302. It is an active chip with no clock of its own. Pins are `VCC`, `DATA` and `GND`. Every pin is required. `DATA` is open drain into `GND` behind `low_resistance`, and the part reads `DATA` through `input_threshold`, fractions of its supply. It reads the netlist's `temperature` and `humidity`, which the netlist's `world` must declare, as [World](#world) says. The sensor's internal pull-up is not part of this kind. A part file adds it as a resistor from `VCC` to `DATA`.

Every time is the typical of Aosong's AM2302 product manual, version 1.1, table 6. A host low on `DATA` of at least 0.8 ms (`Tbe`) is a start. 30 us after the line rises (`Tgo`), the sensor pulls `DATA` low for 80 us and releases it for 80 us (`Trel`, `Treh`). Then each of 40 bits, most significant first, is low for 50 us (`TLOW`) and released for 26 us for a 0 or 70 us for a 1 (`TH0`, `TH1`). Last, the sensor pulls the line low for 50 us (`Ten`) and releases it. The bits are humidity in tenths of a %RH, then temperature in tenths of a degC, 16 bits each, then the low byte of the sum of those four bytes (table 5). Temperature's top bit is its sign and the 15 below it are the magnitude, so -10.1 degC is `0x8065`. A value rounds to the nearest tenth, and one outside 0 to 100 %RH or -40 to 80 degC reads as its nearer end.

A read sends the last measurement, and the end of each reply starts the next one (the note under figure 6, and section 7.3). So a read sends what the sensor measured as the read before it ended. The first read after power-on sends what it measured at the end of its 2 s warm-up (v1.1 section 7.4; V1.0 p. 6 section 5.4 step 1). A measurement reads the world when it starts. The sensor answers no start inside its 2 s warm-up, or within 2 s of the last start it answered (v1.1 section 7.1, note 3; V1.0 p. 5 note under figure 8). Such a start gets no reply and is `chip.protocol` rule `interval` the first time. A low under 0.8 ms is no start and breaks no rule. The sheets guarantee the sensor from 3.3 V (V1.0 p. 2 table 2 and p. 4 section 3.1) and give no typical start. The simulated one, a typical sensor, runs once `VCC` over `GND` reaches 3.0 V, an estimate from the 3 to 5 V Adafruit sells it for, and turns off below 2.7 V, a guess. Between 3.0 V and 3.3 V it answers and warns [`rating.supply_low`](diagnostics.md#ratingsupply_low). While off it leaves `DATA` released, ignores starts, and loses its held measurement; when power returns it warms up for 2 s before answering.

It draws 500 uA while measuring and 15 uA while dormant, the typicals of v1.1 table 4. The older V1.0 table 2 gives 1.2 mA measuring. Neither sheet gives the warm-up's current, so the model assumes the measuring current through the whole 2 s warm-up. Neither gives how long a measurement draws either, so the model takes it from v1.1 table 4's 300 uA average when read every 2 s. Measuring for `t` of each `T = 2 s` gives `500 t + 15 (T - t) = 300 T`, so `t = T (300 - 15) / (500 - 15) = 1.1753 s`. The sensor draws 500 uA for that long from each start it answers, which covers its reply of about 5 ms, and 15 uA otherwise. Every draw holds at or above 3.3 V and fades below it as `3 x^2 - 2 x^3`, with `x` the supply over 3.3 V, to none at 0 V.

While off it draws what it draws on powering up, the 500 uA faded the same way. Neither sheet gives a draw below 3.3 V. Drawing nothing while off would let a supply too weak for the warm-up current, such as one through 10 kohm, rise over 3.0 V while the sensor is off and fall under 2.7 V once it is on, with no point to settle at. With the same load on both sides of the gate, such a supply settles below 3.0 V, warns [`rating.supply_low`](diagnostics.md#ratingsupply_low), and every read times out, as a `ws2812`'s idle current does for its rail. A `VCC` left unwired settles the same way, fed only through the part's 45 kohm pull-up from `DATA`.

`sensor` is optional: `dht22`, the default, or `dht11`, the DHT11 of Aosong's product manual, version 1.3. A `dht11` answers as above with its own numbers. A start is a low of at least 10 ms, the `Tbe` minimum of table 10, where the text asks a sketch for 18 ms. The reply comes 13 us after the line rises, 83 us low and 87 us released, and each bit is 54 us low, then released for 24 us for a 0 or 71 us for a 1. The last low is 54 us. The bytes are the humidity in whole %RH, 0, the temperature's whole degrees, its tenths with the sign as their top bit, and the sum. It reads 5 to 95 %RH and -20 to 60 degC. It warms up for 1 s, answers a start at most every 2 s, and draws 1 mA while measuring and 60 uA otherwise (section 5.3). The manual gives no length for a measurement. The model takes 0.25 s, from the 0.5 mA measuring, 0.1 mA standby and 0.2 mA average at one read a second of D-Robotics' older DHT11 sheet.

`packages/engine/tests/circuits/atmega-dht22` is a Nano with a DHT22 on `D2`, the part's 45 kohm pull-up and 5.1 kohm more. `AREF` sits on `5V`, so no net floats. It runs `packages/engine/tests/firmware/sketch/dht22.hex`, which reads the sensor every 2 s and prints `n=1 t=23.4 h=61.7`. The world steps from 23.4 degC and 61.7 %RH to -10.1 degC and 40 %RH at 3 s, and the third read prints `n=3 t=-10.1 h=40.0`. The part is:

```json
{
  "name": "dht__sensor",
  "kind": "dht22",
  "pins": { "VCC": "nano__5V", "DATA": "nano__D2", "GND": "nano__GND" },
  "low_resistance": {
    "value": 37.5, "unit": "ohm"
  },
  "input_threshold": {
    "low": {
      "value": 0.3, "unit": "1"
    },
    "high": {
      "value": 0.7, "unit": "1"
    }
  }
}
```

| Field | Unit | Rule |
| --- | --- | --- |
| `low_resistance` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`.

A `dht22`'s `ratings` object is optional, with an optional `supply_min` on `VCC` and an optional `temperature` range. `parts/dht22` carries -40 to 80 degC, the measuring range of the AM2302 Technical Manual's table 3 (page 2), whose note 1 limits the working scope to the same range. The sheet gives no narrower range for its accuracy, only figure 3's error curve over it. Past either end the part reads that end, which the sheet does not specify, and warns [`rating.temperature`](diagnostics.md#ratingtemperature). A `dht22` has no `i`, `v`, or `p`. Its logic signal is `DATA`. It joins `DATA` to `GND` through the stage its drive stamps. `VCC`'s draw fades to none at 0 V, so it needs another DC path.

### DS18B20

`kind` is `ds18b20`, a Maxim DS18B20 1-Wire digital thermometer. It is an active chip with no clock of its own and a 1-Wire target. Pins are `GND`, `DQ` and `VDD`. Every pin is required. `DQ` is open drain into `GND` behind `low_resistance`, and the part reads `DQ` through `input_threshold`, fixed volts over `GND`. The bus needs a pull-up, which is not part of this kind. It reads the netlist's `temperature`, which the netlist's `world` must declare.

Every value is the Maxim DS18B20 datasheet's, REV 042208. A low on `DQ` of at least 300 us is a reset. 30 us after `DQ` rises the part pulls it low for 120 us, its presence pulse (`tPDHIGH`, `tPDLOW`, p. 15 and p. 20). A shorter low is a time slot: a write slot reads as 1 when the line rises within 30 us and as 0 otherwise, and in a read slot the part sends a 0 by holding `DQ` low from 100 ns to 30 us after the fall. Parts on one bus share it as a wired AND, so a ROM search finds each of them.

The ROM is family code `0x28`, the 48-bit `serial` least significant byte first, and a CRC-8. Without `serial` the serial is the first 6 bytes of the SHA-256 of the part's name, so two parts on one bus differ. The ROM commands are Search ROM, Read ROM, Match ROM, Skip ROM and Alarm Search, and the function commands are Convert T, Write, Read and Copy Scratchpad, Recall E2 and Read Power Supply, which reads 1, external power. Convert T takes the sheet's maximum time for the resolution, 93.75, 187.5, 375 or 750 ms from 9 to 12 bits (p. 8 Table 2), and read slots during it read 0 and then 1. At its end the part reads the world, clamps it to -55 to 125 degC, and stores it in 1/16 degC steps, rounded to the resolution, with the low bits that resolution leaves undefined set to 0. The scratchpad powers up at 85 degC and 12 bits. `TH`, `TL` and the resolution live in an EEPROM that Copy Scratchpad writes in 2 ms, kept for one run only. The alarm flag is set when the whole degrees of a reading are at or above `TH` or at or below `TL`.

A reset with `VDD` at or below 0.1 V over `GND` gets no presence pulse and is `chip.unmodeled_feature` with feature `parasite_power` the first time, since parasite power is not modelled. A Read Scratchpad during a conversion answers the last finished reading and is `chip.protocol` rule `converting` the first time. The conversion runs on. Read slots right after Convert T are the way to wait, and break no rule. The part runs once `VDD` reaches 3.0 V and is off below 2.7 V: it leaves `DQ` released, ends any conversion and powers up again at 85 degC. `VDD` draws 1 mA while it converts or writes the EEPROM and 750 nA otherwise (p. 19).

| Field | Unit | Rule |
| --- | --- | --- |
| `low_resistance` | `ohm` | the resistor's |
| `input_threshold.low` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.high` | `V` | the resistor's |
| `serial` | `1` | an integer from 0 to 2^48 - 1, else rule `serial`; optional |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`.

A `ds18b20`'s `ratings` object is optional, with optional `supply_min` and `supply_max` on `VDD`, `supply_voltage`, the ceiling on `VDD` and `DQ` over `GND`, `pin_margin`, how far they may sit below `GND`, and a `temperature` range. `parts/ds18b20` carries the sheet's 3.0 V to 5.5 V supply, its -0.5 V to 6.0 V absolute maximum on any pin, and its -55 to 125 degC operating range (p. 19). A supply above `supply_max` and below `supply_voltage` keeps the part running and warns `rating.voltage`. A `ds18b20` has no `i`, `v`, or `p`. Its logic signal is `DQ`.

### HC-SR04

`kind` is `hc_sr04`, an HC-SR04 ultrasonic distance sensor. It is an active chip with no clock of its own and one live input, `distance`, in `m`. Pins are `VCC`, `TRIG`, `ECHO` and `GND`. Every pin is required. `TRIG` is read through `input_threshold`, fixed volts over `GND`, and `ECHO` drives push-pull between `VCC` and `GND` through `output`.

The part runs once `VCC` reaches 4.5 V and turns off below 4.05 V (Cytron HC-SR04 User's Manual V1.0, §4.0 p. 6; 10 % release hysteresis). While powered and idle, `ECHO` drives low and `VCC` draws 2 mA typical; during a burst and echo pulse it draws 15 mA typical (ElecFreaks HC-SR04 datasheet p. 1; Cytron V1.0 §4.0 p. 6). A `TRIG` high pulse of at least 9 us starts a measurement on its falling edge: after an 8-cycle 40 kHz burst (200 us), the sensor samples `distance` and drives `ECHO` high for the round-trip time at 343 m/s (20 °C dry air, Handson Technology V2.0 §5.3 p. 9; no temperature compensation). Distances below 2 cm clamp to 2 cm (blanking floor), and distances strictly above 4 m hold `ECHO` high for the 38 ms no-obstacle timeout (Cytron V1.0 §5.0 p. 7). A shorter `TRIG` high pulse is ignored and raises `chip.protocol` rule `trigger_width` the first time. The sheets ask for at least 10 us and give no width at which the sensor stops answering, so 9 us is an estimate: the shortest a 10 us delay counted in whole microseconds lasts, as `delayMicroseconds(10)` does on an ESP32.

| Field | Unit | Rule |
| --- | --- | --- |
| `output` | `V`, `ohm` | push-pull stage (`high_drop`, `low_drop` >= 0; `high_resistance`, `low_resistance` > 0) |
| `input_threshold.low` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.high` | `V` | the resistor's |
| `distance` | `m` | value object or `steps` waveform, at least 0, else rule `range` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `input_threshold.low`.

An `hc_sr04`'s `ratings` object is optional, with optional `supply_min` and `supply_max` on `VCC` over `GND` (`supply_min` below `supply_max`). `parts/hc-sr04` carries Cytron V1.0's 4.5 V to 5.5 V operating supply range. An `hc_sr04` has no `i`, `v`, or `p`. Its logic signal is `TRIG`.

### HC-SR501

`kind` is `hc_sr501`, an HC-SR501 PIR motion sensor module: a BISS0001 PIR controller behind an HT7133-1 3.3 V regulator. It is an active chip with no clock of its own. Pins are `VCC`, `OUT` and `GND`. Every pin is required. `OUT` drives `output_high` over `GND` when high and `GND` when low, behind `output_resistance` either way, since the regulator's rail sets the level and not `VCC`. Its current comes from `GND`, where on the board it comes from `VCC` through the regulator. `VCC` draws 50 uA while the module runs, the sheet's quiescent maximum.

`motion` is a live input: whether the lens sees a body move. It is `0` or `1` in unit `1`, a value or a `steps` waveform as a potentiometer's `position` is, described in [Source waveforms](#source-waveforms), and a session moves it as it moves `position`. Another level is `netlist.value` with rule `range` on `motion`, `motion.initial` or `motion.events[k].level`.

Every timing is the HC-SR501 product description's, the makers' sheet with no revision. The module runs once `VCC` reaches 4.5 V, its minimum supply (p. 1, p. 3), and is off below 4.05 V, where it holds `OUT` low and forgets its state. For `warmup` after it powers up it takes no motion, and motion that holds past the warm-up triggers at its end. The sheet gives about a minute (p. 1 and p. 3), and a real module may pulse `OUT` up to three times in that minute, which the model leaves out. A trigger drives `OUT` high 1 ps after `motion` rises. With `retrigger`, the sheet's H jumper setting and its default (p. 3), `OUT` stays high while motion lasts and falls `delay` after the last motion ends, so motion again inside the delay holds it high. Without it, `OUT` falls `delay` after the trigger, whatever the motion does. After `OUT` falls the module ignores motion for 2.5 s, its block time (p. 3), and then triggers at once if motion still holds. Page 1 gives the block time as 0.2 s, and the board's own parts, R33 1 Mohm and CY2 100 nF in the BISS0001 sheet's `Ti = 24 x R9 x C7`, give 2.4 s, so the model takes 2.5 s.

| Field | Unit | Rule |
| --- | --- | --- |
| `output_high` | `V` | the resistor's |
| `output_resistance` | `ohm` | the resistor's |
| `warmup` | `ps` | a whole number from 0 to 60 s, else rule `range` |
| `delay` | `ps` | a whole number from 5 s to 300 s, else rule `range` |
| `retrigger` | bool | |
| `motion` | `1` | 0 or 1, else rule `range` |

A break is `netlist.value` with the field, and a wrong unit is `netlist.unit` with the same field. `parts/hc-sr501` carries the sheet's 3.3 V output, R14's 1 kohm from the schematic (p. 2), a 60 s warm-up, the shortest 5 s delay and the retriggering jumper. Its `warmup` and `delay` params set the last two.

An `hc_sr501`'s `ratings` object is optional, with optional `supply_min` and `supply_max` on `VCC`. `parts/hc-sr501` carries the sheet's 4.5 V to 20 V supply (p. 1, p. 3). A supply above `supply_max` keeps the part running and warns `rating.voltage`. The module has a diode in series with `VCC`, so a supply under its ground warns [`rating.supply_reversed`](diagnostics.md#ratingsupply_reversed) only past -2 V, a figure orbe assumes. An `hc_sr501` has no `i`, `v`, or `p`. Its logic signal is `OUT`.

### SD card

`kind` is `sd_card`, a high capacity SD card (SDHC) on SPI. "SD" below is the SD Physical Layer Simplified Specification, version 3.01. It is an active chip with no clock of its own. Pins are `VCC`, `GND`, `CS`, `SCLK`, `DI` and `DO`. Every pin is required.

`CS`, `SCLK` and `DI` read through `input_threshold`, fractions of `VCC`. Where the sender's bus runs as [records](engine.md#records), each record carries the card's answer, so `DO` stays off and its level is not checked. On a bus that keeps its edges `DO` drives through `output` while `CS` is low. There the card picks each byte it shifts out as the byte before it ends, as a mode 0 target does.

`holds_output` is for a module whose buffer never lets go of `DO`. It drives `DO` low wherever the card drives nothing, with `CS` high or the card out, as long as it has its supply. The level a real buffer puts there is that of its own floating input, so low is a guess. A record's bytes from another chip on that net then read 0. When another chip but a microcontroller has an output on the net of `DO`, the first clock with `CS` high is [`chip.protocol`](diagnostics.md#chipprotocol) with rule `miso_held`.

`inserted` is a live input: whether the card is in its socket, `0` or `1` in unit `1`, a value or a `steps` waveform as an [HC-SR501](#hc-sr501)'s `motion` is. It is `1` when left out.

The card powers up in SD mode, where it answers nothing, until a `CMD0` with `CS` low (SD 7.2.1). It takes the block reads and writes, single and of many, the erase commands `CMD32`, `CMD33` and `CMD38`, the CRC switch `CMD59`, and the CSD, CID, OCR and status. A command for another register or mode is [`chip.unmodeled_feature`](diagnostics.md#chipunmodeled_feature) with feature `sd_command`, and answers illegal command. The card is ready 20 ms after the first `ACMD41`, where the specification allows 1 s. As a real high capacity card, it stays idle for a host that sent no `CMD8`, or that leaves HCS out of its first `ACMD41`. It reads a block in 1 ms, the `TAAC` of its CSD. After each block it takes, after the end of a write of many and after an erase it is busy for `write_time`. The specification gives an erase only a longest time, so an erase that takes one block's is a guess.

A block holds its new bytes once the card is no longer busy with it. A card pulled, or with its supply lost, before then keeps the old ones. It then starts again in SD mode. The specification has no state for a full card. The file system on it runs out of clusters.

| Field | Unit | Rule |
| --- | --- | --- |
| `output.*` | `V`, `ohm` | the ATmega328P's |
| `input_threshold.low`, `input_threshold.high` | `1` | the ATmega328P's |
| `image` | a blob | optional, the card's first bytes, by the [Blobs](#blobs) rules. Every other byte is 0 |
| `blocks` | count | blocks of 512 bytes, a multiple of 1024 from 1024 to 67108864 (32 GB) that holds `image`, else rule `range` |
| `write_time` | `ps` | optional, 4 ms when left out, a whole number from 1 to 500 ms, else rule `range`. 4 ms is the typical time by the CSD, and 500 ms the longest (SD 4.6.2.2) |
| `holds_output` | boolean | optional, `false` when left out |
| `inserted` | `1` | optional, 0 or 1, else rule `range` |

An `sd_card`'s `ratings` object is optional, with optional `rail_margin`, `input_voltage`, `supply_voltage` and `supply_min`. `VCC` takes from `-rail_margin` to `supply_voltage` over `GND`, and each input from `-rail_margin` to `VCC + rail_margin`, or to `input_voltage` over `GND` whatever `VCC` is when the part gives it, as a 5 V tolerant buffer in front of the card takes.

`VCC` draws 0.3 mA idle, 65 mA while it reads and 76 mA while it is busy, an industrial card's typicals at 3.3 V. The card runs once `VCC` reaches 2.7 V (SD 2) and is off below 2.43 V, a band the specification does not give, so it is a guess. An `sd_card` has no `i`, `v`, or `p`. Its logic signals are `CS`, `DI` and `SCLK`.

### BMP280

`kind` is `bmp280`, a Bosch BMP280 temperature and pressure sensor, BST-BMP280-DS001-26. It is an active chip with no clock of its own and an I2C target. Pins are `VDD`, `VDDIO`, `GND`, `CSB`, `SDI`, `SCK` and `SDO`. Every pin is required. `SDI` is open drain into `GND` behind `low_resistance`. `SCK`, `CSB` and `SDO` are inputs. The part reads those four through `input_threshold`, fractions of `VDDIO`. It does not hold `SCK`. `SDO` low selects address 0x76 and `SDO` high selects 0x77. A write sends pairs of a register address and its data, and does not step to the next register after a byte (§5.2.1, Figure 7). A read steps to the next register after each byte (§5.2.2). `CSB` low is SPI mode, where the part does not answer on I2C. A sketch that sends it its I2C address then gets `chip.protocol` rule `spi`, and one that clocks it over SPI gets `chip.unmodeled_feature` with feature `spi`. A part nothing talked to gets neither. A `1` written to `spi3w_en` is `chip.unmodeled_feature` with feature `spi3w`. 3-wire SPI and every SPI transfer are not modelled.

It reads the netlist's `temperature` and `pressure`, which the netlist's `world` must declare. Register `0xD0` reads `0x58`. The trimming words at `0x88` to `0x9F` are the compensation example's, and a measurement stores the raw sample that §3.11.3's integer formulas compensate back to the world. Temperature is clamped to -40 to 85 °C and pressure to 30000 to 110000 Pa. The typical measurement time is Table 13, `1.5 ms + 2.0 ms * osr_t + 2.0 ms * osr_p`. Normal mode then waits the `t_sb` of Table 11. Forced mode measures once and returns to sleep. A mode write during a conversion waits until it ends, and a second write before then is ignored. A write to `config` (0xF5) in normal mode is ignored (§4.3.5); the first write that would change `config` is `chip.protocol` rule `config_in_normal`, while a write that leaves `config` unchanged is silent. Write sleep mode to `ctrl_meas` (0xF4) before `config`; writes in sleep or forced mode are silent and take effect. Writing `filter` clears the IIR, and the next sample passes through (§3.3.3). Writing `0xB6` to `0xE0` is the power-on reset. The NVM copy that sets `im_update` takes no time, so that bit stays 0.

| Field | Unit | Rule |
| --- | --- | --- |
| `low_resistance` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `ratings.supply_voltage`, `ratings.pin_margin` | `V` | greater than 0, else rule `positive` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`.

`ratings.supply_voltage` is the ceiling on `VDD` and `VDDIO` over `GND`. `ratings.pin_margin` is how far any pin but `GND` may sit below `GND`, and how far `CSB`, `SDI`, `SCK` and `SDO` may sit above `VDDIO`. A pin exactly on the edge is inside. Table 3 gives 4.25 V and 0.3 V. Past either, the pin warns [`rating.voltage`](diagnostics.md#ratingvoltage).

`ratings.temperature` is the operating range the world's temperature is read against. `parts/bmp280` carries Table 2's operational range, -40 to 85 °C (page 7). Table 2's full accuracy range is 0 to 65 °C, and the sheet's minimums and maximums hold over it. The model reads the world exactly inside the whole operational range. Past it the part keeps answering, reads the nearer end, which the sheet does not specify, and warns [`rating.temperature`](diagnostics.md#ratingtemperature).

`VDD` draws the Table 2 typical into `GND`: 0.1 µA asleep, 0.2 µA in the standby of normal mode, 325 µA while temperature is measured and 720 µA while pressure is measured. The part starts once `VDD` rises to 1.71 V and `VDDIO` to 1.2 V, the Table 2 minimums, and stops once either falls below 90 % of its own, 1.54 V or 1.08 V. The sheet gives no falling threshold, so that band is a guess. Off, it draws its 0.1 µA of sleep, faded below 1.71 V, leaves `SDI` released, and starts from reset when the supply comes back. Above the 3.6 V operating maximum, and with `CSB`, `SDI`, `SCK` or `SDO` past `VDDIO` + 0.3 V, it keeps answering, as a real part mostly does, and the ratings warn. A `bmp280` has no `i`, `v`, or `p`. Its logic signals are `SCK`, `SDI`, `CSB` and `SDO`. It joins `SDI` to `GND` through the stage its drive stamps. `VDDIO` draws no current of its own, so it needs another DC path. The draw on `VDD` is a current, so a net reached only through it still floats.

### BME280

`kind` is `bme280`, a Bosch BME280 humidity, pressure and temperature sensor, BST-BME280-DS001-24. Its fields, pins, thresholds, ratings and I2C are a `bmp280`'s: the sheet gives the same addresses (§6.2), input and output levels (Table 32), supply minimums (Table 1) and absolute maximums (Table 5), and calls the part register compatible with the BMP280 (§5.2). The `bmp280` rules above hold, with these differences.

It reads the netlist's `temperature`, `humidity` and `pressure`, which the netlist's `world` must declare. Register `0xD0` reads `0x60`. The temperature and pressure trimming words are the `bmp280`'s, since §4.2.3's temperature and pressure code is the BMP280's. The humidity words at `0xA1` and `0xE1` to `0xE7`, laid out as Table 16 says, are 75, 362, 0, 313, 50 and 30. The sheet gives no example, and with these the 16-bit raw value spans 0 to 100 %RH over the whole temperature range. A measurement stores the raw humidity that §4.2.3's 32-bit code compensates back to the world, clamped to 0 to 100 %RH. That code steps about 0.011 %RH every two raw codes, so a reading lands within 0.006 %RH of the world. Humidity has no IIR (§3.4.4). A host compensates it with the temperature register's `t_fine`, so while the IIR holds temperature back, humidity reads off by that lag, as on the part.

`ctrl_hum` (0xF2) sets humidity oversampling, and a write takes effect at the next write to `ctrl_meas` (§5.4.3). While a mode write waits for a conversion to end, a `ctrl_hum` write is ignored (§3.3.1). A skipped humidity reads `0x8000` (Table 20). The typical measurement time is §9.1's, `1 ms + [2 ms * osr_t] + [2 ms * osr_p + 0.5 ms] + [2 ms * osr_h + 0.5 ms]`, where each bracket counts only when that measurement runs. Normal mode waits the `t_sb` of Table 27, whose codes `110` and `111` are 10 ms and 20 ms.

`VDD` draws the Table 1 typical into `GND`: 0.1 µA asleep, 0.2 µA in the standby of normal mode, and during a measurement, in Figure 6's order, 205 µA for the first millisecond (§9.5), 350 µA while temperature is measured, 714 µA while pressure is measured and 340 µA while humidity is measured. A `VDD` below 1.71 V resets the part. A `VDDIO` below 1.2 V with `VDD` up keeps the registers and any conversion running, and the part does not answer on I2C until `VDDIO` returns (§3.2). Data register shadowing (§4.1) is not modelled: a conversion that ends during a burst read changes the registers it has not read yet.

`ratings.temperature` on `parts/bme280` is Table 4's operational range, -40 to 85 °C.

### MPU-6050

`kind` is `mpu6050`, an InvenSense MPU-6050 accelerometer, gyroscope and thermometer, PS-MPU-6000A-00 Rev 3.4 and RM-MPU-6000A-00 Rev 4.2. It is an active chip with no clock of its own and an I2C target. Pins are `VDD`, `VLOGIC`, `GND`, `SCL`, `SDA` and `AD0`. Every pin is required. `SDA` is open drain into `GND` behind `low_resistance`. The part reads `SCL`, `SDA` and `AD0` through `input_threshold`, fractions of `VLOGIC`. It does not hold `SCL`. `AD0` low selects address 0x68 and `AD0` high selects 0x69 (PS §9.2). `WHO_AM_I` (0x75) reads 0x68 at either address.

It reads the netlist's `temperature`, which the netlist's `world` must declare, and six live inputs: `accel_x`, `accel_y` and `accel_z` in `g`, from -16 to 16, and `gyro_x`, `gyro_y` and `gyro_z` in `deg/s`, from -2000 to 2000. Each is a value object or a `steps` waveform, as a potentiometer's `position` is, and a session's `set` moves it while the run goes on. Without one an input is 0, but `accel_z`, which is 1, level and still.

Every register resets to 0x00 but `PWR_MGMT_1` (0x6B), which resets to 0x40, so the part powers up asleep (RM §3). Asleep, the data registers keep what they hold, zeros after a reset. Out of sleep the part copies its inputs into the data registers as each transfer starts, the instant the serial interface leaves idle (RM §4.17), so a burst read of `ACCEL_XOUT_H` (0x3B) to `GYRO_ZOUT_L` (0x48) reads one sample. Each axis scales by the range `ACCEL_CONFIG` and `GYRO_CONFIG` select, 16384, 8192, 4096 or 2048 counts per g and 131, 65.5, 32.8 or 16.4 counts per deg/s (PS §6.1 and §6.2), rounds to the nearest count and holds at -32768 and 32767. `TEMP_OUT` is `(temperature - 36.53) * 340` (RM §4.18), held while `TEMP_DIS` is set. `CLKSEL` 7 stops the sampling as sleep does. `INT_STATUS` reads `DATA_RDY_INT` set while the part samples. `DEVICE_RESET` and `SIG_COND_RESET` act as RM §4.27 and §4.28 say. The FIFO stays empty.

The sample rate, the low-pass filter, the FIFO, the DMP, the auxiliary I2C master and bypass, the `INT` pin, FSYNC, low-power cycling, axis standby and self-test are not modelled. A write that turns one on is a `chip.unmodeled_feature` warning the first time: feature `fifo`, `dmp`, `aux_i2c`, `interrupt`, `low_power` or `self_test`, in [diagnostics.md](diagnostics.md#chipunmodeled_feature).

| Field | Unit | Rule |
| --- | --- | --- |
| `low_resistance` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `accel_x`, `accel_y`, `accel_z` | `g` | from -16 to 16, else rule `range`; optional |
| `gyro_x`, `gyro_y`, `gyro_z` | `deg/s` | from -2000 to 2000, else rule `range`; optional |
| `ratings.supply_voltage`, `ratings.pin_margin` | `V` | greater than 0, else rule `positive` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. A `steps` level that breaks its input's range uses that level's field, such as `accel_x.events[0].level`. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`.

`ratings.supply_voltage` is the ceiling on `VDD` over `GND`. `ratings.pin_margin` is how far any pin but `GND` may sit below `GND`, and how far `VLOGIC`, `SCL`, `SDA` and `AD0` may sit above `VDD`. `parts/mpu6050` carries PS §6.9's 6 V and 0.5 V. The optional `supply_min`, `supply_max` and `io_supply_min` are PS §6.3's 2.375 V and 3.46 V on `VDD` and 1.71 V on `VLOGIC`, and the optional `temperature` range is §6.9's -40 to 105 degC.

`VDD` draws PS §6.3's typicals into `GND`, 3.8 mA while it samples and 5 µA asleep. The part starts once `VDD` rises to 2.375 V and `VLOGIC` to 1.71 V, and stops once either falls below 90 % of its own, 2.14 V or 1.54 V. The sheet gives no falling threshold, so that band is a guess. Off, it draws its 5 µA of sleep, faded below 2.375 V, leaves `SDA` released, and starts from reset, asleep, when the supply comes back. An `mpu6050` has no `i`, `v`, or `p`. Its logic signals are `SCL`, `SDA` and `AD0`. It joins `SDA` to `GND` through the stage its drive stamps. `VLOGIC` draws no current of its own.

### QMI8658

`kind` is `qmi8658`, a QST QMI8658 accelerometer, gyroscope and thermometer, QMI8658A Datasheet Rev A. It is an active chip with no clock of its own and an I2C target. Pins are `VDD`, `VDDIO`, `GND`, `SCL`, `SDA`, `SA0`, `CS`, `INT1` and `INT2`. Every pin is required. Its fields, its six live inputs and its `temperature` are those of an [`mpu6050`](#mpu-6050), except that `gyro_x`, `gyro_y` and `gyro_z` run from -2048 to 2048 `deg/s`.

`SA0` low is address 0x6B, and `SA0` high or open is 0x6A (§16.3.1). `CS` low is SPI, and the part does not answer on I2C then. `SA0` and `CS` have 200 kohm to `VDDIO`, so an open `CS` is I2C. `SDA` is open drain into `GND` behind `low_resistance`. `INT1` and `INT2` float until `CTRL1` turns them on, and then drive both ways through `low_resistance` (§6). The part reads `SCL`, `SDA`, `SA0` and `CS` through `input_threshold`, fractions of `VDDIO`.

A register address moves on after each byte once `ADDR_AI` in `CTRL1` is set. Until then a burst repeats one register (§16.1). `WHO_AM_I` reads 0x05 and `REVISION_ID` 0x7C.

Each sensor samples at its output rate, and its registers hold that sample until the next.

- `CTRL2` and `CTRL3` pick the full scale, ±2 to ±16 g and ±16 to ±2048 dps, at 16384 to 2048 counts per g and 2048 to 16 counts per deg/s. A value rounds to the nearest count and holds at -32768 and 32767. Each value is two bytes, low byte first, with `BE` in `CTRL1` set or clear.
- The accelerometer alone samples at 1000, 500, 250, 125, 62.5 or 31.25 Hz, or at 128, 21, 11 or 3 Hz in low power. With the gyroscope on, both rates are 7174.4 Hz or a half, a quarter and so on down to 28.025 Hz.
- The first sample comes 3 ms after `aEN` and 150 ms after `gEN` in `CTRL7` (§7.3). With both on, the samples of both start again at the gyroscope's first.
- `STATUS0` has a bit for each sensor with a new sample, and a read clears it. The time stamp counts the samples of the faster sensor, and starts at 0 with the accelerometer. The temperature is in 1/256 °C, 8 times a second.
- `INT2` rises at each sample unless `DRDY_DIS` is set, and is back low before the next. Outside the sync mode, `STATUSINT` bits 1 and 0 read the levels of `INT1` and `INT2`.
- In the sync mode, `CTRL7` bit 7, a read of `STATUSINT` locks the sample that is there, and a read of the last byte of the enabled sensors ends the lock. Samples in between are dropped (§13). Outside it, a read that runs across a sample can take some bytes from each.
- A command in `CTRL9` sets `CmdDone` in `STATUSINT`, and raises `INT1` unless `CTRL8` bit 7 is set. `00h` clears both. `10h` copies the firmware version and the chip's number, which a reset does too. `11h` and `12h`, the pull-ups and the clock gating, are taken and change nothing.
- `B0h` in `RESET` (0x60) and a supply that comes back clear every register. The part acknowledges its address again after 200 µs, the start-up delay of §3.3.1. Any other value in `RESET` does nothing. After 14 ms it has started, and 0x4D reads 0x80. A register write before that is dropped, and is [`chip.protocol`](diagnostics.md#chipprotocol) rule `init_write`. A part that is powered as the run starts has started, since a run starts at the sketch, after the time a real board spends in its boot ROM and its bootloader.

`VDD` draws the typicals of Tables 15 to 17 into `GND`: 132 to 182 µA with the accelerometer on, 30 to 55 µA in its low power, 651 to 908 µA with the gyroscope, 750 to 1004 µA with both, 15 µA with both off, 8 µA with both off at a low-power rate and 6 µA with `SensorDisable` set. The part starts once `VDD` and `VDDIO` are both 1.71 V, and stops once either falls below 1.54 V.

`ratings.supply_voltage` is the ceiling on `VDD` and `VDDIO` over `GND`, 3.6 V in Table 5. `ratings.pin_margin` is how far any pin but `GND` may sit below `GND`, and how far each other pin may sit above `VDDIO`, 0.3 V.

The QMI8658C is the same chip on paper, and parts sold under that name answer with 0x7C and take `CTRL9`'s acknowledge, as the QMI8658A sheet says. The QMI8658C Datasheet Rev 0.9 differs in this: it gives the revision 0x79, up to 150 ms to start, a gyroscope that is on after 60 ms, rates of 7520 Hz and its halves with the gyroscope on, idle currents of 20 to 50 µA, a `CmdDone` that a read of `STATUSINT` clears, and no enable bits for `INT1` and `INT2`. In the sync mode it holds `INT2` high until a read of `STATUS0`. It also has the AttitudeEngine, which `CTRL7` bit 3 turns on and which gives turns and velocities in 0x49 to 0x56. The QMI8658A sheet has that bit reserved.

These are estimates, to check on a real chip:

- The 14 ms to start after a reset. The datasheet gives 15 ms at most, and drivers wait just that.
- The pulse on `INT2`, half a period. The datasheet says its width depends on the rate.
- That the first samples are right. The datasheet says the filter needs 3 periods to give the right values, and not what it gives until then.
- That both sensors sample on one clock, and where that clock starts.
- That a command is done at once, and that a sample is locked at once. The datasheet gives a lock 2 to 270 µs.
- The firmware version and the chip's number, which a driver only prints.
- That `CmdDone` shows in `STATUSINT` also when `CTRL8` puts the handshake on `INT1`.
- The 1.54 V it stops at.

SPI, the FIFO, the AttitudeEngine, a magnetometer, the tap, step and motion engines, wake on motion, self-test, calibration and offsets are not modelled, and neither is the delay of the low-pass filters. Asking for one, or for a range or a rate the datasheet does not have, is one [`chip.unmodeled_feature`](diagnostics.md#chipunmodeled_feature) warning, feature `motion_access`, or `attitude_engine` for the AttitudeEngine. A sensor with no such rate gives no samples, and the warning comes once it has been on for 20 ms, since a driver turns the accelerometer on some milliseconds before the gyroscope. The 200 kohm the datasheet has on `SCL` and `SDA` is left out, so a bus needs its own pull-ups.

A part file cannot name this kind yet.

### AXP2101

`kind` is `axp2101`, an X-Powers AXP2101 power chip with a charger and a fuel gauge, AXP2101 Datasheet V1.4. It is an active chip with no clock of its own and an I2C target at address 0x34. Pins are `VBUS`, `BAT`, `VSYS`, `GND`, `DCDC1`, `ALDO1`, `SCK`, `SDA`, `IRQ`, `PWROK` and `PWRON`. Every pin is required.

| Field | Unit | What it is |
| --- | --- | --- |
| `rails` | | Each rail as the chip starts, `{ "voltage": …, "on": … }` by its name: `DCDC1` to `DCDC5`, `ALDO1` to `ALDO4`, `BLDO1`, `BLDO2`, `CPUSLDO`, `DLDO1` and `DLDO2`. `DCDC1` and `ALDO1` are required. A rail left out is off, at its lowest voltage. |
| `battery_charge` | `1` | A live input, how full the battery is, 0 to 1. |
| `low_resistance` | `ohm` | From `SDA`, `IRQ` or `PWROK` to `GND` while it is low. |
| `vbus_resistance` | `ohm` | From `VBUS` to `VSYS`. |
| `battery_resistance` | `ohm` | From `BAT` to `VSYS`. |

The rails' start values are burned into the chip in its factory, and a board maker orders a chip with its own. So they are fields of the part. The datasheet gives none. A `voltage` that the rail has no setting for is [`netlist.value`](diagnostics.md#netlistvalue), rule `step`. The world must declare a `temperature`, which the chip reports as its own.

`VBUS` feeds `VSYS` while it is a supply, from 3.9 V until it falls under 3.75 V. Without it `BAT` does, from 2.5 V until it falls under 2.4 V. `DCDC1` and `ALDO1` are switches from `VSYS`. Each one needs a [`linear_regulator`](#linear-regulator) from its pin to the board's rail, with the rail's voltage as its `output_voltage`, and the current that rail can give as its limit. While a rail is off its pin is at `GND` through 100 ohm. With a `reverse_diode` on the regulator, the rail's capacitors empty through it, as the real chip empties them. A rail comes on softly (§6.5.4.2), through 10 ohm for 2 ms, so its capacitors take half an ampere at most. Where that is over what the rail can give for long, a `sustained` rating of the regulator's current with a `tau` of 1 ms leaves it out. The other 12 rails are registers alone.

- A supply on `VBUS` turns the chip on. A battery alone does not, until `PWRON` is held for the 512 ms of `ONLEVEL` (§6.5.4). All rails come on together, and `PWROK` goes high after its delay.
- `REG10` bit 0 turns the rails off, and bit 1 turns them off and on again. So does a hold of `PWRON` for `OFFLEVEL`, 6 s unless a sketch changes it, and a `VSYS` under 2.6 V. `PWROK` goes low 4 ms before the rails go. A rail that a write turns off loses its voltage, the ESP32's own too.
- Holding `PWRON` low is a press. The chip pulls it up with 100 kohm (Table 4-1), here to `VSYS`. `REG49` has a bit for its fall, its rise, a short press and one of `IRQLEVEL` or longer, 1.5 s unless a sketch changes it. It also has the coming and going of `VBUS` and of the battery, `REG4A` the start and the end of a charge, and `REG48` the two low battery levels and a new percentage. A bit is set only while its enable bit in `REG40` to `REG42` is, a write of 1 clears it, and `IRQ` is low while one is set (§6.12).
- The ADC measures `BAT`, `VBUS`, `VSYS` and the chip's temperature every 100 ms, on the channels `REG30` turns on. `TS` reads 25 °C. With no supply on `VBUS` its channel reads 16372, as M5Unified's authors measured on a CoreS3 with nothing connected ([`AXP2101_Class.inl`](https://github.com/m5stack/M5Unified/blob/9aac9ffe76ad186583d9a155dc45bb98e551976c/src/utility/power/AXP2101_Class.inl#L235-L240)). XPowersLib and M5Unified say 0 then, and a driver that reads the register alone says 16.4 V.
- The charger runs while `VBUS` is over `BAT` and `REG18` has it on. It draws the trickle, precharge or constant current of its registers from `VBUS` into `BAT`, until `BAT` is at the target of `REG64`. It starts again 0.1 V under it. `REG01` tells its state, and never the constant voltage one.
- `REGA4` is `battery_charge` in percent. The battery is the circuit's own, such as a voltage source, and neither charges nor drains.

`ratings.vbus_voltage` is the ceiling on `VBUS` over `GND`, and `ratings.pin_voltage` the one on every other pin. `ratings.below_ground` is how far any pin may sit below `GND`. `ratings.vbus_max` is the most operating `VBUS`.

These are estimates, to check on a real chip:

- The 10 ms from what turns the chip on to its rails, their 2 ms of 10 ohm, and the 16 ms a press must last.
- What the factory burns in besides the rails: `ONLEVEL` at 512 ms, a long hold that turns the chip off, `PWROK` after 8 ms, and the charge current of 300 mA.
- That a battery that comes in does not turn the chip on.
- The 100 ms between two rounds of the ADC, and 1 ms from a write that asks for one to it.
- That a battery is there from 1 V to 0.3 V over the charge target.
- 0.01 ohm in a rail's switch, 100 ohm from a rail that is off to `GND`, and the 40 µA the chip takes itself, which the datasheet gives for its rails off.
- The scale of the chip's temperature, and the 0x4A of `REG03`, which drivers tell it by. Both are XPowersLib's.
- That a burst goes on to the next register.
- That `VBUS` reads the CoreS3's 16372 on every board, also with a little voltage left on the pin. The chip here takes nothing from a `VBUS` that is no supply, so the pin keeps its charge unless the board has something that drains it.

A battery alone feeds `VSYS` here before `PWRON` is held, where the real chip keeps that switch open until then (§6.5.2). The rails are off either way.

The chip does not limit the current from `VBUS`, does not add the battery's to it, and does not turn off on a rail that is short or on a `VBUS` over 7 V. The charge's timers, its fall at the end, the battery's thermistor, the sleep, the watchdog, `CHGLED`, `RTCLDO1`, `RTCLDO2` and the button cell's charger are not modelled. Asking for a feature that would change what the board does is one [`chip.unmodeled_feature`](diagnostics.md#chipunmodeled_feature) warning, `power_rail`, `power_charger`, `power_gauge` or `power_access`. A register that changes nothing here, such as the mode of `CHGLED`, holds what is written and stays quiet.

A part file cannot name this kind yet.

### DS3231

`kind` is `ds3231`, a Maxim DS3231 real-time clock, 19-5170 Rev 10, 3/15. It is an active chip whose clock the netlist never sees and an I2C target at address 0x68. Pins are `VCC`, `GND`, `SCL`, `SDA` and `INT`, the sheet's `INT/SQW`. Every pin is required. `SDA` and `INT` are open drain into `GND` behind `low_resistance`, and the pull-ups are not part of this kind. The part reads `SCL` and `SDA` through `input_threshold`, fractions of `VCC`. It reads the netlist's `temperature`, which the netlist's `world` must declare.

The cell behind the sheet's `VBAT` is a live input, `cell`, and no pin: 1 with a good cell in and 0 without. A session's `set` moves it while the run goes on.

`time` is what the clock says at t = 0, in whole seconds from 1970-01-01 00:00:00 on the clock itself, which knows no zone. The part has then been counting on its cell since before the run. Without `time` it is new: it starts at 2000-01-01 00:00:00 when `VCC` first comes up, with `OSF` set.

- The time registers count seconds to years in 12 or 24-hour mode, with the 29th of February each fourth year. A START, and the register pointer's step from 0x12 to 0x00, copies them for the master, so a read crosses no second. A write of the seconds starts the second again.
- Each alarm is compared as a second begins, by its mask bits and `DY/DT`, and sets `A1F` or `A2F`. With `INTCN` set, `INT` pulls low while a flag and its enable bit are both set. With `INTCN` clear it is the square wave, at 1 Hz, 1.024 kHz, 4.096 kHz or 8.192 kHz, and at 1 Hz it falls as the second begins.
- The flags in the status register take only a 0.
- The thermometer reads the world in 0.25 °C steps 2 s after the chip starts, then each 64 s, and when `CONV` is set. A conversion takes 125 ms. A part with `time` has its first reading at t = 0.
- The part runs on `VCC` from 2.3 V, and off it below 2.07 V. The sheet gives no level for that, so the 10 % band is a guess. On the cell alone it counts, compares and measures, and does not answer on I2C. The sheet lets a chip answer there while its bus is pulled up. Below 2.575 V, the power-fail voltage, `INT` lets go unless `BBSQW` is set. `EOSC` stops the clock on the cell alone, which sets `OSF`. With neither supply it loses every register.
- `VCC` draws 100 µA into `GND`, between the sheet's typical 85 µA at 3.3 V and 120 µA at 5 V.

The clock is exact, so the aging register is kept and changes nothing. The 32 kHz output, `RST` and the drain on the cell are not modelled. A write that turns the 32 kHz output on again is one [`chip.unmodeled_feature`](diagnostics.md#chipunmodeled_feature) warning, feature `output_32khz`. `eeprom` says that an EEPROM sits beside the chip on its module, at address 0x57. Nothing answers there, and the first call to it is one warning, feature `module_eeprom`.

| Field | Unit | Rule |
| --- | --- | --- |
| `low_resistance` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `time` | `s` | a whole number of the years 2000 to 2099, else rule `range`, and with no cell at t = 0 rule `no_cell`; optional |
| `cell` | `1` | 0 or 1, a value object or a `steps` waveform |
| `eeprom` | | true or false, false by default |
| `ratings.supply_voltage`, `ratings.pin_margin` | `V` | greater than 0, else rule `positive` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`.

`ratings.supply_voltage` is the ceiling on every pin over `GND`, whatever `VCC` is, and `ratings.pin_margin` how far one may sit below `GND`. `parts/ds3231` carries the sheet's 6 V and 0.3 V, its 2.3 V to 5.5 V supply and the DS3231SN's -40 to 85 degC. A `ds3231` has no `i`, `v`, or `p`. Its logic signals are `SCL` and `SDA`.

### HX711

`kind` is `hx711`, an Avia Semiconductor HX711 24-bit ADC for weigh scales, V2.0. Pins are `VSUP`, `BASE`, `AVDD`, `AGND`, `INNA`, `INPA`, `INNB`, `INPB`, `PD_SCK`, `DOUT` and `DVDD`. Every pin is required.

The chip samples `INPA`, `INNA`, `INPB`, `INNB` and `AVDD` over `AGND` when each conversion ends, and converts `V(inp) - V(inn)` against `AVDD` into a 24-bit two's-complement reading with full scale `±0.5 * AVDD / gain`, saturated at `0x800000` and `0x7FFFFF`. `DOUT` is push-pull through `output`, and `PD_SCK` reads through `input_threshold`, fractions of `DVDD`. `BASE` switches `VSUP` (0.01 ohm on, 100 kohm to `AGND` off) to feed the board's analog regulator while the chip runs.

`fast` selects `RATE`: `false` for 10 Hz with 400 ms settling, `true` for 80 Hz with 50 ms settling. After `DOUT` falls, 25 to 27 pulses on `PD_SCK` shift out 24 bits (100 ns after each rising edge), pull `DOUT` high on pulse 25, and choose the next conversion's channel and gain (25: A/128, 26: B/32, 27: A/64). Holding `PD_SCK` high for 60 us powers the chip and `BASE` down; bringing it low wakes it with the last choice and a new settling time. The chip runs on `DVDD` from 2.6 V (releases below 2.34 V), drawing 1.5 mA running and 0.5 uA powered down.

`chip.protocol` rules: `read_early` (clocked 24 pulses with no reading ready or a 28th pulse in one read), `read_short` (1 to 24 pulses then none for a full conversion period), and `common_mode` (active channel input outside `AGND + 1.2 V` to `AVDD - 1.3 V`). `INPA`, `INNA`, `INPB` and `INNB` are DC paths to `AGND` for `net.floating` so an unused channel stays quiet, and converting a channel with an undriven input warns [`net.undriven`](diagnostics.md#netundriven) (`analog_input`). Only conversions on a channel chosen by a read's pulses count for `common_mode` and `net.undriven`, so a channel-B-only build stays quiet on the default power-on conversion until reset by a supply cut.

| Field | Unit | Rule |
| --- | --- | --- |
| `output` | | push-pull stage for `DOUT` |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `fast` | | `true` (80 Hz) or `false` (10 Hz) |
| `ratings.supply_min`, `ratings.supply_max` | `V` | optional `ratings` object; positive values or `null`, `supply_min < supply_max` |

An `hx711` has no `i`, `v`, or `p`. Its logic signal is `PD_SCK`.
### NEO-6M

`kind` is `neo6m`, a u-blox NEO-6M GPS receiver, NEO-6 Data Sheet GPS.G6-HW-09005-E and protocol GPS.G6-SW-10018-F. It is an active chip whose clock the netlist never sees. Pins are `VCC`, `GND`, `TXD`, `RXD` and `TIMEPULSE`, and every pin is required. `TXD` and `TIMEPULSE` are push-pull through `output`. `RXD` reads through `input_threshold`, fractions of `VCC`, with `pull_up` to `VCC`, and leaks to `VCC` and `GND` through 5.5 Mohm each, powered or not.

- `TXD` sends NMEA sentences at 9600 baud, 8N1, and changes its pin at each edge. Five `TXT` lines follow 100 ms after `VCC` comes up. Each second of UTC then has `RMC`, `VTG`, `GGA`, `GSA`, `GSV` and `GLL`, from 50 ms into it. Neither time is in a source, so both are guesses.
- The first fix comes at the first whole second after `first_fix` under the sky since power-up. Once the part had one, it takes 1 s. Without a fix the sentences have empty fields, and `RMC`, `GGA` and `GLL` keep the time once it is known.
- The live inputs are read as a second begins, and that second's sentences hold that one reading. A place is exact to 0.00001 minutes. The satellites are the protocol's own example, ten in view and eight in use.
- `RMC` and `VTG` leave the course out below 0.1 m/s, where the receiver freezes it. `GGA`'s geoid separation is 0.
- `TIMEPULSE` is high for the first 100 ms of each second with a fix.
- The part runs from 2.7 V and stops below 2.43 V. The sheet gives no level for that, so the 10 % band is a guess. It loses its place, its time and the byte on its way, and starts cold.
- `VCC` draws 47 mA into `GND` while the part searches and 39 mA with a fix.

A whole UBX message or `$PUBX` line on `RXD` with a right checksum is one [`chip.unmodeled_feature`](diagnostics.md#chipunmodeled_feature) warning, feature `gps_command`, and changes nothing. The part ignores any other line, as a real one does.

| Field | Unit | Rule |
| --- | --- | --- |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `output.high_resistance`, `output.low_resistance`, `pull_up` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `time` | `s` | UTC at t = 0, a whole number of seconds from 1970-01-01 00:00:00 in the years 2000 to 2099, else rule `range` |
| `first_fix` | `ps` | a whole number from 1 s to 3600 s, else rule `range` |
| `latitude`, `longitude` | `deg` | from -90 to 90 and from -180 to 180, else rule `range`; a value object or a `steps` waveform |
| `altitude` | `m` | from -1000 to 50000, the same way |
| `speed` | `m/s` | from 0 to 500, the same way |
| `course` | `deg` | from 0 to 360, the same way |
| `fix` | `1` | 0 or 1, whether the part sees the sky, the same way |
| `ratings.supply_voltage`, `ratings.pin_margin` | `V` | greater than 0, else rule `positive` |

`ratings.supply_voltage` is the ceiling on `VCC` and `RXD` over `GND`, and `ratings.pin_margin` how far one may sit below `GND`. `parts/neo-6m` carries the sheet's 3.6 V and 0.5 V, 10 mA through an output, and its 2.7 V to 3.6 V supply. A `neo6m` has no `i`, `v`, or `p`. Its logic signal is `RXD`.

### 74HC595

`kind` is `hc595`, a 74HC595 8-bit shift register with 3-state storage outputs. It is an active chip with no clock of its own. Pins, in DIP order, are `QB`, `QC`, `QD`, `QE`, `QF`, `QG`, `QH`, `GND`, `QHp`, `SRCLR`, `SRCLK`, `RCLK`, `OE`, `SER`, `QA` and `VCC`. `QHp` is the datasheet's QH'. Every pin is required.

`SER` shifts into the first stage on the rising edge of `SRCLK`. `RCLK` rising copies the shift register to the storage register, which drives `QA` to `QH`. When both clocks rise at the same time the storage register takes the shift register as it was, so the shift register stays one clock ahead. `SRCLR` low clears the shift register and leaves the storage register alone. `OE` high turns `QA` to `QH` off. `QHp` follows the shift register's last stage and stays driven. The registers power on cleared (a real SNx4HC595 has no power-on reset in SCLS041J, so its flip-flop state at power-on is undefined). At power-up (t = 0 and every re-power), `QA` to `QH` follow the `OE` level settled at that instant with no propagation delay (there is no prior enabled state to transition from): they stay off while `OE` is high and come up driven low while `OE` is low, while `QHp` drives low. After power-up, each change waits its propagation delay, then the drives update: 17 ns from `SRCLK` to `QHp` and from `RCLK` to `QA`–`QH`, 18 ns from `SRCLR` low to `QHp`, 15 ns for `OE` to enable and 23 ns for `OE` to disable. Those are the typicals at 4.5 V, 50 pF and 25 C.

`QA` to `QH` drive through `output`, and `QHp` through `serial_output`. High is `high_drop` under `VCC` behind `high_resistance`, and low is `low_drop` over `GND` behind `low_resistance`. The chip powers up once `VCC` over `GND` rises to 2 V, the section 6.3 recommended minimum, and powers down once it falls below 1.8 V. Powered down, those stages are open, the inputs do nothing (a clock, a latch or a clear there is ignored), and the shift and storage registers clear back to their power-on state so register contents do not survive a power loss; once `VCC` returns to 2 V, `QA` to `QH` follow the settled `OE` immediately with no propagation delay (off while `OE` is high, driven low while `OE` is low) and `QHp` drives low. The sheet gives no power-on reset or falling threshold, so the 1.8 V is a guess. The model has each pin's diode from `GND` and leaves out the diode to `VCC`, so a pin above `VCC` does not charge `VCC`. The inputs read through `input_threshold`, fractions of the supply. `ratings.pin_current` bounds the current of each output, and `ratings.supply_current` bounds the current through `VCC` and through `GND`. With no `basis`, each is a 10.2 ms RMS, the same default as an `atmega328p` pin current. `ratings.input_margin` is how far `SER`, `SRCLK`, `RCLK`, `SRCLR` and `OE` may sit below `GND` and above `VCC`, and `ratings.output_margin` is the same for `QA` to `QH` and `QHp`. The part uses 0.5 V, section 6.1: an input may be -0.5 V to VCC + 0.5 V, and IIK is ±20 mA when it is outside 0 to VCC; an output has the same voltage range, and IOK is ±20 mA when it is outside 0 to VCC. A pin exactly on the edge is inside. The part keeps shifting. The diode from `GND` clamps below ground, and the diode to `VCC` is left out, so a pin above `VCC` stays where the circuit drives it and draws no clamp current.

| Field | Unit | Rule |
| --- | --- | --- |
| `output.high_resistance`, `output.low_resistance`, `serial_output.high_resistance`, `serial_output.low_resistance` | `ohm` | the resistor's |
| `output.high_drop`, `output.low_drop`, `serial_output.high_drop`, `serial_output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `ratings.pin_current`, `ratings.supply_current` | `A` | greater than 0, or `null` to leave that current unrated |
| `ratings.input_margin`, `ratings.output_margin` | `V` | greater than 0, or `null` to leave that window unrated |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`. The `ratings` object is required. A missing key is `netlist.syntax`.

An `hc595` has no `i`, `v`, or `p`. Its logic signals are `SER`, `SRCLK`, `RCLK`, `SRCLR` and `OE`. It joins each output to `VCC` and to `GND` through the stage its drive stamps, so those nets are not floating while the output is off. `VCC` draws only what the outputs source, so it needs another DC path, and so does `GND`.

### 74AHCT125

`kind` is `ahct125`, a 74AHCT125 quad buffer with 3-state outputs and TTL inputs. It is an active chip with no clock of its own. Pins, in DIP order, are `OE1`, `A1`, `Y1`, `OE2`, `A2`, `Y2`, `GND`, `Y3`, `A3`, `OE3`, `Y4`, `A4`, `OE4` and `VCC`, the datasheet's 1OE, 1A, 1Y and so on. Every pin is required.

While `OEn` is low, `Yn` drives the level of `An`. While `OEn` is high, `Yn` is off. A change of `An` reaches `Yn` `delay` later, `OEn` falling turns `Yn` on `enable_delay` later, and `OEn` rising turns it off `disable_delay` later. Each gate holds one pending change, so a pulse on `An` shorter than `delay` never reaches `Yn`, and a newer change replaces one still pending. The part keeps no other state.

`Y1` to `Y4` drive through `output`. High is `high_drop` under `VCC` behind `high_resistance`, and low is `low_drop` over `GND` behind `low_resistance`. The inputs read through `input_threshold`, volts over `GND` and not fractions of the supply: a pin reads high once it rises to `high` and low once it falls to `low`, and keeps its level in between. The chip powers up once `VCC` over `GND` rises to 2 V and powers down once it falls below 1.8 V. The sheet characterizes the part from 4.5 V only, so both are estimates, and between them and `ratings.supply_min` the part drives while `rating.supply_low` warns. At power-up, at t = 0 and every re-power, each `Yn` takes the level its `OEn` and `An` hold at that instant, with no delay. Powered down, the outputs are open and the inputs do nothing. The model has each pin's diode from `GND` and leaves out the diode to `VCC`, so a pin above `VCC` does not charge `VCC`.

`ratings.pin_current` bounds the current of each output, and `ratings.supply_current` bounds the current through `VCC` and through `GND`. With no `basis`, each is a 10.2 ms RMS. `ratings.rail_margin` is how far any pin may sit below `GND`, and each `Yn` above `VCC`. `ratings.supply_voltage` is the most `VCC` may sit above `GND`, and `ratings.input_voltage` the most each `An` and `OEn` may, whatever `VCC` is. The optional `ratings.supply_min` and `ratings.supply_max` are the operating range of `VCC` over `GND`.

| Field | Unit | Rule |
| --- | --- | --- |
| `output.high_resistance`, `output.low_resistance` | `ohm` | the resistor's |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.low` | `V` | at least 0, else rule `non_negative` |
| `input_threshold.high` | `V` | greater than 0 |
| `delay`, `enable_delay`, `disable_delay` | `ps` | a whole number greater than 0 |
| `ratings.pin_current`, `ratings.supply_current` | `A` | greater than 0, or `null` to leave that current unrated |
| `ratings.rail_margin`, `ratings.supply_voltage`, `ratings.input_voltage` | `V` | greater than 0, or `null` to leave that window unrated |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`. The `ratings` object is required. A missing key is `netlist.syntax`.

An `ahct125` has no `i`, `v`, or `p`. Its logic signals are `A1` to `A4` and `OE1` to `OE4`. It joins each output to `VCC` and to `GND` through the stage its drive stamps, so those nets are not floating while the output is off. `VCC` draws only what the outputs source, so it needs another DC path, and so does `GND`.

### SG90

`kind` is `sg90`, an SG90 micro servo. It is an active chip with no clock of its own. Pins are `VCC`, `GND` and `SIGNAL`. Every pin is required. `SIGNAL` is a high-impedance input read through `input_threshold`, fractions of the supply. A high pulse's width commands the shaft: 0.5 ms is 0°, 2.4 ms is 180°, and a width outside that clamps at the nearer stop. That travel is the measured one. DroneBot Workshop set an SG90's ends at 500 µs and 2400 µs, and Nick Gammon quoted a 500 µs to 2400 µs spec and measured 0.5 ms to 2.5 ms for 180°. The Luxorparts sheet says 1 ms is 0° (minimum position), 1.5 ms is 90° and 2 ms is 180° (maximum position). The shaft follows the measured travel, so those three widths sit inside it. The speed is 0.12 s per 60° at 4.8 V, Tower Pro's figure, which Luxorparts states at 4.8 V too, and 0.10 s per 60° at 6 V, Luxorparts' figure. Between 4.8 V and 6 V the speed is the straight line through those two. Below 4.8 V, down to 3.0 V, it is the 4.8 V figure times the supply over 4.8 V. Below 4.5 V, the low end of the range the Nano's 5 V pin can read, the first such sample is `chip.supply_low`, work `move`. At 6 V and above it holds the 6 V speed. Below 3.0 V the shaft does not follow, and the draw is the 5 mA hold, so a supply too weak for it settles there. When the moving draw itself pulls the supply under 3.0 V, the shaft holds and the part raises `chip.protocol` rule `supply_sag`, whose message says the supply sags under the servo's moving draw. The draw is then the 5 mA hold, as soon as the rail recovers, so the current and the rail do not stay at the collapsed reading for a solver step. A real SG90 browns out and jitters there, because the controller resets. The model holds the shaft instead of buzzing. A supply that is itself under 3.0 V does not raise `supply_sag`. The AA51880 sheet gives no operating supply range. Its 2.3 V is VREG minimum, the regulator output at Vcc 4.8 V. 3.0 V is the bottom of the operating range 4tronix lists, the lowest such minimum among the cited sheets. A supply that returns above 3.0 V follows the next pulse. The supply is read at every accepted step. The angle a read reports is the shaft's place at that read. It holds the angle when it arrives, and a low of 22 ms, past one 20 ms frame, leaves the shaft where it was. The draw is 5 mA while it holds and 140 mA while it moves, from `VCC` to `GND`, held at 4.8 V. It shows the shaft angle in millidegrees. It has no `ratings` object and no `i`, `v` or `p`. Its logic signal is `SIGNAL`. It joins `VCC` to `GND` through the draw.

| Field | Unit | Rule |
| --- | --- | --- |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`.

### Quadrature encoder

`kind` is `quadrature_encoder`, an incremental rotary encoder's two contacts and its shaft, such as an Alps EC11E. It is an active chip with no clock of its own. Pins are `A`, `B` and `C`. Every pin is required. `A` and `B` each close to the common `C` through `on_resistance` and are open otherwise, so each is open drain into `C`. The pull-ups are not part of this kind. It has no supply and draws nothing.

```json
{
  "name": "enc",
  "kind": "quadrature_encoder",
  "pins": { "A": "clk", "B": "dt", "C": "gnd" },
  "detents": { "value": 0, "unit": "1" },
  "detents_per_turn": { "value": 30, "unit": "1" },
  "pulses_per_turn": { "value": 15, "unit": "1" },
  "detent_time": { "value": 20000000000, "unit": "ps" },
  "on_resistance": { "value": 0.2, "unit": "ohm" }
}
```

The contacts follow a 2-bit Gray code in quarter steps. Clockwise, from both open, `A` closes, then `B` closes, then `A` opens, then `B` opens, so `A` changes first. Counterclockwise is the same steps in reverse. A turn is `4 * pulses_per_turn` quarter steps and a detent is `4 * pulses_per_turn / detents_per_turn` of them. The Alps EC11E15244G1 has 30 detents and 15 pulses, so a detent is two quarter steps and rests with both contacts open or both closed, the stability points of the EC11E catalog's output wave figure.

`detents` is where the shaft is, in detents from where it started, clockwise positive, with no bounds. It is a value in `1` or a `steps` waveform in `1`, described in [Source waveforms](#source-waveforms), and a session's `set` changes it. Without `detents` the shaft starts at 0. The shaft starts on the quarter step nearest `detents` times the quarter steps a detent, with the contacts already in that place at the operating point. A new value does not jump the shaft. It turns one quarter step at a time toward the quarter step nearest that value, one every `detent_time` divided by the quarter steps a detent. From rest the first step comes one such interval after the change, so `n` detents take `n * detent_time`. A change while it turns keeps that cadence and heads for the new place from where it is, so a reversal mid-detent changes one contact at a time and never skips a step.

The part shows the shaft angle, the quarter steps from 0 times 360 degrees over the quarter steps a turn, in millidegrees, saturated to a 32-bit integer. A read between steps reads the angle at that read.

| Field | Unit | Rule |
| --- | --- | --- |
| `detents` | `1` | finite; optional |
| `detents_per_turn` | `1` | a positive integer that divides `4 * pulses_per_turn`, else rule `detents` |
| `pulses_per_turn` | `1` | a positive integer |
| `detent_time` | `ps` | a positive integer |
| `on_resistance` | `ohm` | the resistor's |

A break is `netlist.value` with the field, and a wrong unit is `netlist.unit` with the same field.

`ratings` is optional. When present it holds `current`, the most a closed contact may carry, a rating in `A` or `null`, and `voltage`, the most `A` or `B` may sit above `C`, a value object in `V` or `null`. `parts/ec11-encoder` carries the sheet's 10 mA at 5 V DC rating. A contact past `current` warns `rating.current` and a pin past `voltage` warns `rating.voltage`, both named `#<part>.pin.<pin>`. It has no `i`, `v` or `p`. Its logic signals are `A` and `B`. It joins `A` and `B` to `C` through the contacts.

### Detent knob

`kind` is `detent_knob`, a knob whose two contacts each close for one detent, one contact a direction, such as the knob on a round display board that [Switch](#switch) describes. It is not a quadrature encoder, whose two contacts both change on every detent. It is an active chip with no clock of its own. Pins are `A`, `B` and `C`. Every pin is required. `A` and `B` each close to the common `C` through `on_resistance` and are open otherwise, so each is open drain into `C`. The pull-ups are not part of this kind. It has no supply and draws nothing.

```json
{
  "name": "knob",
  "kind": "detent_knob",
  "pins": { "A": "ec_a", "B": "ec_b", "C": "gnd" },
  "detents": { "value": 0, "unit": "1" },
  "low_time": { "value": 80000000000, "unit": "ps" },
  "detent_time": { "value": 130000000000, "unit": "ps" },
  "on_resistance": { "value": 0.1, "unit": "ohm" }
}
```

A detent clockwise closes `A` and a detent counterclockwise closes `B`, each for `low_time`, and the other contact stays open. On a Guition JC3636K718 a clockwise detent closes the contact on GPIO1, EC1_B, and a counter-clockwise one the contact on GPIO2, EC1_A, so a part for that knob maps the kind's clockwise contact `A` onto the switch's B pin, as `parts/sscm110100/part.jsonc` does. A knob whose contacts turn the other way swaps the two pins.

`detents` is where the knob is, in detents from where it started, clockwise positive, with no bounds. It is a value in `1` or a `steps` waveform in `1`, described in [Source waveforms](#source-waveforms), and a session's `set` changes it. Without `detents` the knob starts at 0. The knob starts on the detent nearest `detents`, half away from zero, with both contacts open. A new value turns the knob one detent every `detent_time` toward the detent nearest that value. Each detent is both contacts open for `detent_time - low_time`, then its contact closed for `low_time`. So from rest the first contact closes `detent_time - low_time` after the change, and `n` detents end with the last contact opening `n * detent_time` after it.

A value that runs ahead of the knob queues. The knob keeps its cadence and plays every detent, each a full close and open, as a hand turning the real knob makes one close and one open a detent and the captures never saw two detents merge into one low. A change while a contact is closed lets it open at its time, then heads for the new value from the detent that close counted, so the two contacts are never closed at once. A change during the open part of a detent that leaves the knob where it is ends the turn there with no close.

The captures saw each low last from 29.4 ms to 331.7 ms, as fast as a hand turned. `low_time` is one fixed time a detent, so a model of that knob picks one inside both lines' ranges, such as 80 ms, and a `detent_time` whose open part is inside the captured idle times, such as 130 ms, which leaves 50 ms open. Those two are not measured typical values. The later measurement, turning at an everyday speed, saw lows of 30 ms to 160 ms, median about 63 ms, about 190 ms apart. The captures, sampled about every 100 us, saw one fall and one rise a detent, so the kind has no bounce.

| Field | Unit | Rule |
| --- | --- | --- |
| `detents` | `1` | finite; optional |
| `low_time` | `ps` | a positive integer at most `9223372036854775807`, else rule `range` |
| `detent_time` | `ps` | an integer above `low_time` and at most `9223372036854775807`, else rule `range` |
| `on_resistance` | `ohm` | the resistor's |

A break is `netlist.value` with the field, and a wrong unit is `netlist.unit` with the same field. A `low_time` or `detent_time` of 0 breaks `positive`.

`ratings` is optional. When present it holds `current`, the most a closed contact may carry, a rating in `A` or `null`, and `voltage`, the most `A` or `B` may sit above `C`, a value object in `V` or `null`. A contact past `current` warns `rating.current` and a pin past `voltage` warns `rating.voltage`, both named `#<part>.pin.<pin>`. It has no `i`, `v` or `p`, and no logic signals of its own. The pins its contacts pull read in the trace of the chip that watches them. It joins `A` and `B` to `C` through the contacts.

`packages/engine/tests/circuit/runs/detent_knob.rs` puts the knob on the ESP32-S3 of `packages/engine/tests/circuits/esp32s3-encoder` in place of its two switches, `A` on GPIO2 and `B` on GPIO1, the opposite of the JC3636K718, whose clockwise contact is on GPIO1, each with its 10 kohm pull-up to 3.3 V, at the 80 ms and 130 ms above. Three detents clockwise, two back and one clockwise pull GPIO2 low four times and GPIO1 twice, each for 80 ms, the app counts each line's falls by interrupt and by its 3 ms poll, and a session that turns the knob live in uneven calls reads the edges and serial rows a batch run writes.

### Pulses replay

`kind` is `pulses_replay`, a pin that replays a list of timed levels. The engine's own tests use it, and no part file can name it. It is an active chip with no clock of its own, and its records are the trains, as [engine.md](engine.md#records) says. Pins are `VCC`, `GND` and `OUT`. Every pin is required.

`OUT` drives `idle` for the whole run. High is `output.high_drop` under `VCC` behind `output.high_resistance`, and low is `output.low_drop` over `GND` behind `output.low_resistance`. The drops are sources, so source stepping scales them. The bits are in the record. No trace that reads the pin shows them.

Each event is one train from `t_ps`. `pulses` is a list of `{ "level", "ps" }`. The levels run in order, each for `ps` picoseconds, and the event ends at `t_ps` plus those durations. The event is sent as a `Pulses` record at its end, on the part's `OUT` net, with `idle` as the record's idle level. An event with a level of 400 us or more is several records, cut where [engine.md](engine.md#records) says. An event that starts exactly when the previous one ends is legal.

| Field | Unit | Rule |
| --- | --- | --- |
| `output.high_resistance`, `output.low_resistance` | `ohm` | the resistor's |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `events[k].pulses[j].ps` | `ps` | greater than 0, else rule `positive` |

An event that breaks a schedule rule is `netlist.schedule` on field `events`, with the `serial` waveform's rules: `at_zero`, `not_increasing`, `overlap` and `overflow`, and `same_state` for an event with no pulses. A duration that would end past the largest time is `overflow`.

A `pulses_replay` has no `ratings` object and no `i`, `v`, or `p`. It has no logic signals. It joins `OUT` to `VCC` and to `GND` through the stage its drive stamps.

### ESP32-S3

`kind` is `esp32s3`, an ESP32-S3 running a bare-metal program or booting an app from its flash, as [esp32s3.md](esp32s3.md) describes. Pins are `VCC`, `GND`, the GPIOs a board can wire (`GPIO0` to `GPIO21`, `GPIO26` to `GPIO32`, and `GPIO38` to `GPIO48`), and `CHIP_PU`. GPIO22 to GPIO25 do not exist, and GPIO33 to GPIO37 belong to the in-package PSRAM. `VCC` and `GND` are required. Every GPIO and `CHIP_PU` are optional. A GPIO with no net is neither stamped nor watched, and its pad reads what it drives. When `CHIP_PU` is wired, it is an input-only watch at `input_threshold` (`0.25 * VDD` / `0.75 * VDD`): pulling it low holds the chip in reset, and releasing it high restarts the chip with reset reason `POWERON_RESET` (`0x01`), preserving external flash writes. GPIO0 low at that release, the download-boot strap, ends the run with `chip.unsupported_setting`. When `CHIP_PU` is omitted, the chip behaves as if `CHIP_PU` were tied high. A pin outside that list is `netlist.pins`.

`packages/engine/tests/circuits/esp32s3-blink` drives the WP7113ID of `packages/engine/tests/circuits/led-5v` from GPIO21 through 330 ohm at 3.3 V. Its part is the second in [its `netlist.json`](../../packages/engine/tests/circuits/esp32s3-blink/netlist.json).

`packages/engine/tests/circuits/esp32s3-hello` boots an ESP-IDF app from the flash instead. Its part replaces `firmware` with the flash's regions and names the mask ROM beside them:

```json
"rom": {
  "sha256": "c0ce0f338d1de1bdc6efbef1591779a2a42c1ab7d759d3c6ae8ae63a7dd34cfd",
  "bytes": 949552
},
"firmware": {
  "flash": [
    {
      "offset": 32768,
      "sha256": "978d83c84af3a8b59ecf9763499ac8c18f4d4231f9499bbe4b2acd99863325be",
      "bytes": 3072
    },
    {
      "offset": 65536,
      "sha256": "98f9055cacf28d25297beccd746ff861abfebb49da89518eb87867f5954a03b9",
      "bytes": 151664
    }
  ]
}
```

`firmware` holds exactly one of `elf` and `flash`. `rom` is present exactly when `firmware` is `flash`.

| Field | Unit | Rule |
| --- | --- | --- |
| `firmware.elf` | a blob | the [Blobs](#blobs) rules, then an ELF executable for the chip's SRAM |
| `firmware.flash` | blobs, each at an `offset` | the [Blobs](#blobs) rules for each, then a flash with an app the bootloader would start |
| `rom` | a blob | only beside `firmware.flash`, the revision 0 ROM, then the [Blobs](#blobs) rules |
| `usb_host` | `true` or `false` | optional, `true` when absent; whether a USB host sits on the USB Serial/JTAG console's D+ and D- |
| `console` | events of `t_ps` and `bytes` | each after t = 0 and after the previous one, with a byte, else `netlist.schedule`; none while `usb_host` is `false`, else rule `no_host` |
| `output.high_drop`, `output.low_drop` | `V` | at least 0, else rule `non_negative` |
| `output.high_resistance`, `output.low_resistance` | `ohm` | the resistor's |
| `pull_up_resistance` | `ohm` | the resistor's |
| `pull_down_resistance` | `ohm` | optional, the resistor's |
| `leakage_resistance` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | inside (0, 1), else rule `fraction` |
| `efuse` | a name | optional, `synthetic` when absent, one of the sets in `packages/socs/espressif/src/s3/efuse.txt`, else `netlist.syntax` |
| `mac` | a MAC, such as `"02:a1:b2:c3:d4:e5"` | optional, the `efuse` set's MAC when absent; six pairs of hex digits joined by `:`, unicast, else `netlist.syntax` |
| `flash_size` | `"16mb"` or `"32mb"` | optional, `"16mb"` when absent, else `netlist.syntax`; the size of the flash `firmware.flash` goes on. In a part file it is behind the preview gate |
| `psram` | `"octal_8mb"` | optional, none when absent; attaches 8 MB octal DDR PSRAM on SPI0/SPI1 CS1, else `netlist.syntax` |
| `ratings.rail_margin`, `ratings.supply_voltage` | `V` | optional `ratings` object; each greater than 0 or `null` |

A break is `netlist.value` with the dotted field, and a wrong unit is `netlist.unit` with the same field. `input_threshold.low` must be at most `input_threshold.high`. Above it is rule `above_high` on `low`. `pull_down_resistance` may be absent. A store that sets `FUN_WPD` on a pad with a net, while the part names none, ends the run with `chip.unsupported_setting`, `IO_MUX` `pull_down`, and writes nothing. A pad with no net is never stamped, so that store is kept. A netlist that never turns a netted pad's pull-down on keeps the meaning it had before the field, and the version stays 0.

`firmware.elf` names a 32-bit little-endian Xtensa ELF executable. Parse loads each loadable segment with a nonzero memory size. A segment must lie inside one SRAM window, from `0x4037_0000` to `0x403e_0000` on the instruction bus or from `0x3fc8_8000` to `0x3fd0_0000` on the data bus, and no two segments may reach the same byte of SRAM through either window. The entry must lie in a segment on the instruction bus. A blob that is not such an executable is `netlist.firmware` rule `elf`, a segment or an entry outside those windows is rule `unmapped`, and two segments on one byte are rule `overlap`, each with `line` `null`. The function symbols and untyped labels of the symbol table name a PC in a diagnostic.

`firmware.flash` places each region's blob on the flash, 16 MB or the 32 MB `flash_size` names, at its `offset`, a byte count from the flash's start, and every byte no region places reads `0xFF`. A region past the end of the flash, or on a byte an earlier region placed, is `netlist.firmware` rule `region`. The partition table is at `0x8000`. The app is the factory app partition, else `ota_0`, as ESP-IDF's second-stage bootloader picks it while otadata is blank. The app partition must hold an ESP-IDF app image for the ESP32-S3, chip ID 9, whose checksum holds, and whose SHA-256 holds when its header says one follows. A flash with no partition table, no such app partition, a partition past the flash's end, otadata that is not blank, or an image that breaks one of those rules is rule `image`. The table's MD5 row is not checked. Each image segment must lie inside the instruction or data cache window, `0x4200_0000` to `0x4400_0000` or `0x3c00_0000` to `0x3e00_0000`, an SRAM window, or RTC fast or slow memory, and the entry must lie in a segment in the instruction-bus SRAM window, else rule `unmapped`. Each of these has `line` `null`. The image has no symbol table here, so a diagnostic's `symbol` is `null`.

`usb_host` may be absent, which keeps a host on the port. With `false` the port has none, as a board with nothing in the socket wired to GPIO19 and GPIO20: the host reads nothing the firmware sends there and starts no 1 ms frame, as [esp32s3.md](esp32s3.md#what-it-models) says. A scene writes `false` for a chip whose GPIO19 and GPIO20 reach a USB socket's `DM` and `DP` with no host mated with it, whichever of the socket and the plug the layout mates, and for a chip whose GPIO19 and GPIO20 share one net, which carries no USB. A host is a plug that holds a `usb-host-5v`, as each USB cable part does. The scene leaves the field out otherwise.

`console` may be absent. Each event is bytes the host sends the console at `t_ps`. A `console` with an event while `usb_host` is `false` is `netlist.value` on field `console`, with rule `no_host` and `value` the number of events, since no host is there to send them. An event at t = 0, at or before the previous event, or with no bytes is `netlist.schedule` on field `console`, with rule `at_zero`, `not_increasing` or `same_state`. A byte above 255 is `netlist.syntax`. Each byte reaches the chip at the first tick at or after `t_ps`, as [esp32s3.md](esp32s3.md#what-it-models) says. `packages/engine/tests/circuits/esp32s3-screen` sends `g`, the byte 103, at 100 ms, the byte its app waits for before it draws:

```json
"console": [{ "t_ps": 100000000000, "bytes": [103] }]
```

`rom` names the mask ROM's ELF, which Espressif publishes for each chip revision. The model runs one ROM, revision 0's, so `rom` must have its SHA-256 and length, `c0ce0f338d1de1bdc6efbef1591779a2a42c1ab7d759d3c6ae8ae63a7dd34cfd` and 949,552 bytes. Another value, `rom` beside `firmware.elf`, or no `rom` beside `firmware.flash` is rule `rom`. `packages/scene/rom` holds that ELF, and a scene's chip that sets no `rom` runs it. No engine example commits it. `packages/engine/scripts/blobs.sh` copies the committed file into a cache folder by pinned hash when the cache lacks a good copy, and fetches Espressif's release only when that file is absent or does not hash to the pinned value. It prints the folder for `--blobs`.

Each GPIO with a net drives high through `output.high_resistance` from `VCC`, drives low through `output.low_resistance` into `GND`, pulls up through `pull_up_resistance` to `VCC`, pulls down through `pull_down_resistance` to `GND`, pulls both ways through both, or is off, as the firmware sets it. In each of those states it also leaks through `leakage_resistance` to `VCC` and through another to `GND`. It reads high above `input_threshold.high` times `V(VCC) - V(GND)` over `GND`, and low at or below `input_threshold.low` times it.

A GPIO from `GPIO1` to `GPIO20` with a net is also an ADC input: channel n of ADC1 is `GPIO{n+1}` and channel n of ADC2 is `GPIO{n+11}`. A conversion reads `V(pin) - V(GND)` at the store that starts it and gives the code the chip's calibration maps back to that voltage, as [esp32s3.md](esp32s3.md#the-sar-adcs) says. The pad draws no current for it: it stamps only its drive, pulls and leakage. A conversion of a pad with no net ends the run with `chip.unsupported_setting`, `SENS` `pad_no_net`.

`efuse` names the eFuse set the chip's read registers hold, which sets its MAC, its revision and the ADC calibration IDF reads. `packages/socs/espressif/src/s3/efuse.txt` holds the sets, one section each. `synthetic` is the default. `format-test` is not a board: it is a made-up summary excerpt the parser test reads. Another name is `netlist.syntax`, with a message that lists the sets. A section that does not parse, because it names a field that is not in the csv or a calculated name, is `netlist.syntax` too, and the message names the field. A netlist without the field keeps the meaning it had before it, and the version stays 0. [esp32s3.md](esp32s3.md#the-sar-adcs) says what the synthetic set's calibration reads. A board's set is a new section in `efuse.txt`. It needs no code. For each field, copy the raw unsigned value `espefuse summary` prints in parentheses, in decimal, `0x` hex or `0b` binary. Copy `MAC` as the address summary prints. Copy `PSRAM_CAP` and `PSRAM_CAP_3` as summary prints those two lines. Do not copy `PSRAM_CAPACITY` or `WAFER_VERSION_MINOR`: espefuse calculates them (`PSRAM_CAP_3 << 2 | PSRAM_CAP`, and `WAFER_VERSION_MINOR_HI << 3 | WAFER_VERSION_MINOR_LO`) and they are not fields IDF reads. An ADC field's meaning column is sign-and-magnitude, and `adc_info` decodes it that way; raw `0x81` is 129 to IDF and `-4` to `adc_info`, so copy `0x81`.

```json
"efuse": "synthetic"
```

`mac` is the chip's Wi-Fi station MAC, which the read registers hold in place of the `efuse` set's, where IDF reads it. A group address, with bit 0 of its first byte set, is `netlist.syntax`, as IDF refuses one for a base MAC. A netlist without the field keeps the set's MAC. A scene writes the field for every `esp32s3`. It is the first 6 bytes of the SHA-256 of the chip's dotted path in the scene, such as `board.mod.u1`, with bit 0 of the first byte cleared and bit 1 set, so a locally administered unicast address. Each chip then has its own MAC, which stays the same from run to run and on every machine.

```json
"mac": "02:a1:b2:c3:d4:e5"
```

The example's values are Table 5-4 of the ESP32-S3 Series Datasheet v2.2, at 3.3 V and 25 C.

| Field | Value | Reading |
| --- | --- | --- |
| `output.high_resistance` | 16.5 ohm | `IOH` 40 mA at `VOH` 2.64 V, 0.8 VDD, with drive strength 3, so 0.66 V over 40 mA. |
| `output.low_resistance` | 17.68 ohm | `IOL` 28 mA at `VOL` 0.495 V with drive strength 3, so 0.495 V over 28 mA. |
| `output.*_drop` | 0 V | Each stage is a resistance from its rail. |
| `pull_up_resistance` | 45 kohm | `RPU`, typical. |
| `pull_down_resistance` | 45 kohm | `RPD`, typical. The example leaves it out, and `packages/engine/tests/circuits/esp32s3-pulls` names it. |
| `leakage_resistance` | 66 Mohm | `IIH` and `IIL` at most 50 nA, so 3.3 V over 50 nA. |
| `input_threshold` | 0.25 and 0.75 | `VIL` at most 0.25 VDD and `VIH` at least 0.75 VDD. |

Each GPIO with a net is a DC path to `VCC` and to `GND` in every drive state, through its leakage. An `esp32s3` has no `i`, `v`, or `p`. Its `ratings` object is optional, with `rail_margin`, `supply_voltage`, `supply_min`, `pin_current` and `supply_current`. With `pin_current`, each GPIO with a net is rated by its current out of the pin, through its stage, its pulls and its leakage. With `supply_current`, `VCC` and `GND` are rated by the sums of those currents and the chip's own draw. With `rail_margin`, `CHIP_PU` has no ceiling over `VCC` where its net holds only resistors to `VCC` or `GND`, diodes from `VCC` to the pin, switches to `GND` and at most 12 uF to `GND` without an `initial` voltage, and no other pin of the chip. Espressif recommends 10 kohm and 0.1 to 1 uF there (ESP32 and ESP32-S3 Hardware Design Guidelines, Schematic Checklist, "Chip Power-up and Reset Timing"), and makers commonly add 1 to 10 uF across `EN` or `RST` and `GND` for automatic uploads; that capacitor holds the pin over a supply that falls faster. Any other part on the net keeps the ceiling. With `draw`, the chip draws its own current from `VCC` to `GND` through a conductance, the current of the row it stands in over 3.3 V, the supply ESP32-S3 Series Datasheet v2.2 Section 5.6.1 measures each current at, which moves linearly to a new row's over 5 us. [esp32s3.md](esp32s3.md#its-supply-draw) says which row it stands in. Without `draw` it draws only what its pins pass. Its logic signals are its GPIOs with nets and `CHIP_PU` when wired, each the level that pin reads, such as `#u1.logic.GPIO21` or `#u1.logic.CHIP_PU`. Its console writes `traces/serial.csv` as usart `USB_SERIAL_JTAG`, and each UART byte as `UART0`, `UART1` or `UART2`. Its SPI2 sends each transfer as a `Spi` record with the nets of the GPIOs the matrix routed its CS, SCLK and data lines to, as [esp32s3.md](esp32s3.md#behind-the-seam) says, so an `st77916` on those nets takes it. `traces/link.csv` holds the records, and the file is written for every `esp32s3`, as the header alone when SPI2 sent none.

### ESP32

`kind` is `esp32`, a classic ESP32 that starts from its mask ROM and its flash, as [esp32.md](esp32.md) describes. Pins are `VCC`, `GND`, the GPIOs a board can wire (`GPIO0` to `GPIO5`, `GPIO12` to `GPIO19`, `GPIO21` to `GPIO23`, `GPIO25` to `GPIO27` and `GPIO32` to `GPIO39`), and `CHIP_PU`, which boards label EN. GPIO6 to GPIO11 carry the flash, GPIO20 is on one package only, and the numbers left out do not exist. `VCC` and `GND` are required.

| Field | Unit | Rule |
| --- | --- | --- |
| `rom` | a blob | the ROM of chip revision 0, which revision 1 also carries, or revision 3, then the [Blobs](#blobs) rules |
| `firmware.flash` | blobs, each at an `offset` | the [Blobs](#blobs) rules for each, then a 4 MB flash the ROM can start from |
| `output` | | as an `esp32s3`'s |
| `sdio_high_resistance` | `ohm` | the resistor's |
| `pull_up_resistance`, `pull_down_resistance`, `leakage_resistance` | `ohm` | the resistor's |
| `input_threshold.low`, `input_threshold.high` | `1` | as an `esp32s3`'s |
| `mac` | a MAC | optional, as an `esp32s3`'s |
| `draw.off`, `draw.light_sleep`, `draw.deep_sleep`, `draw.wifi_rx`, `draw.wifi_tx.dsss`, `draw.wifi_tx.ofdm`, `draw.wifi_tx.ht`, and `idle`, `one_core` and `two_cores` of each of `draw.cpu.mhz_40`, `draw.cpu.mhz_80`, `draw.cpu.mhz_160` and `draw.cpu.mhz_240` | `A` | optional `draw` object, with every key; each greater than 0 |
| `ratings` | | optional, as an `esp32s3`'s, with optional `sdio_current` and `sink_current` in `A` |

`rom` picks the chip's revision. Its SHA-256 and length are `bef39889393de40d7ae8dcf1cfe0bba32435a96a0b6ec35839724a9fddd6049f` and 845,900 bytes for revision 1, or `920b70635440517866aab2230964a570d2cf2b676658d93c52fbac108c1cca31` and 857,500 bytes for revision 3. Another value is `netlist.firmware` rule `rom`. The ROM reads the bootloader at `0x1000`, and the bootloader the partition table at `0x8000`. A flash without either is rule `image`. What the bootloader finds past those it prints, as on a board. A region past the end of the 4 MB, or on a byte an earlier region placed, is rule `region`.

Each GPIO with a net drives, pulls and leaks as an `esp32s3`'s does, but for two groups. GPIO16 and GPIO17, in the `VDD_SDIO` domain, drive high through `sdio_high_resistance`. GPIO34 to GPIO39 neither drive nor pull. A GPIO reads its level through `input_threshold`. The ones an ADC has a channel on, GPIO0, GPIO2, GPIO4, GPIO12 to GPIO15, GPIO25 to GPIO27 and GPIO32 to GPIO39, are also sampled as `V(pin) - V(GND)`.

The values are Table 5-3 of the ESP32 Series Datasheet v5.3, at 3.3 V and 25 C. They are an `esp32s3`'s, with `sdio_high_resistance` 33 ohm beside them, from `IOH` 20 mA at `VOH` 2.64 V.

The table gives them at the most of the pad's four drive strengths, and so do `output` and `sdio_high_resistance`. Table IO_MUX's note 8 puts the strengths at about 5, 10, 20 and 40 mA, so each step down doubles a pad's resistances. That doubling is an estimate, since the sheet's table has no figure for a lower strength. A pad starts one step down, at 33 ohm high and 35.36 ohm low, and at 66 ohm high on GPIO16 and GPIO17. `gpio_set_drive_capability()` sets another.

`ratings.pin_current` bounds what a GPIO sources. `ratings.sdio_current` bounds it on GPIO16 and GPIO17, and `ratings.sink_current` what any GPIO sinks. Without either, `pin_current` holds there too. The sheet characterizes 40 mA, 20 mA and 28 mA.

With `draw`, the chip draws the current of the row it stands in, at 3.3 V, as [esp32.md](esp32.md#its-supply-draw) says. Without it, the chip draws only what its pins pass.

### Infrared receiver

`kind` is `ir_receiver`, a 38 kHz infrared demodulator such as a TL1838 or VS1838B. Pins are `OUT`, `GND` and `VCC`. Every `ir_remote` in the netlist reaches every `ir_receiver` in it as room light (logical OR of all remotes' active marks), with no wire.

`pull_up_resistance` (`ohm`), `output_resistance` (`ohm`), `quiescent_current` (`A`), `delay` (`s`, turn-on delay) and `pulse_stretch` (`s`, added mark width) follow their unit rules. When `V(VCC) - V(GND)` is above the supply gate (`supply_min`, 2.7 V default, with 10% turn-off hysteresis), `OUT` rests high through `pull_up_resistance` to `VCC` and pulls low through `output_resistance` to `GND` during each received burst (delayed by `delay` and stretched by `pulse_stretch`), drawing `quiescent_current` from `VCC` to `GND`. When unpowered, `OUT` is high impedance and draws no quiescent current. Its logic signal is `OUT`. `ratings` is optional with `supply_min`, `supply_max`, `supply_voltage`, `pin_margin` and `pin_current`.

### Infrared remote

`kind` is `ir_remote`, a self-powered NEC infrared remote control with no electrical pins (`pins` omitted or empty).

`protocol` is `"nec"` and `address` is an 8-bit integer (`0` to `255`). `keys` is an optional scheduled list of `{ "t_ps", "code", "down" }` key-press events; a live session also sends `Setting::Event("key", ...)` with `{ "code", "down" }`. An optional `keymap` maps key names to `{ "code", "label" }` for scene tooling. Pressing a key emits a complete 108 ms NEC frame (9 ms mark, 4.5 ms space, 32 LSB-first bits, 562.5 us stop mark) even if released mid-frame, followed by repeat frames (9 ms mark, 2.25 ms space, 562.5 us stop) every 108 ms while held; holding two keys at once is inhibited until all keys are released.

### Blobs

A blob is an input file the document names instead of holding, such as a firmware image. It is `{ "sha256", "bytes" }`. `sha256` is the file's SHA-256 as 64 lowercase hex digits, and `bytes` is its length, an unsigned integer. The document never holds a blob's contents.

A blob is a file named by its SHA-256. For each blob the netlist names, `orbe-run run` looks in the `blobs` folder beside the netlist file, then in each `--blobs <dir>` in the order given, and nowhere else. The first file under that name whose bytes hash to it is the blob, so a bad copy in one folder does not hide a good copy in another. `orbe-run run` reads no file whose name the netlist does not name. A file under a name the netlist names that cannot be read ends the run with `io_error` only when no folder has a good copy. A `--blobs` folder that cannot be listed ends it with `io_error` too.

A blob the document names that no folder has, a name whose every file hashes to another digest, and a blob whose length is not `bytes` are each `netlist.blob`, as [diagnostics.md](diagnostics.md#netlistblob) says. The run folder copies no blob. `manifest.json` lists each one, as [run-folder.md](run-folder.md#manifestjson) says.

## Ratings

A rating bounds the stress on a part. Every key of a kind's `ratings` object is required, except a resistor's `voltage`, a diode or LED's `reverse_voltage`, an op-amp's and an analog temperature sensor's keys, every relay key, a transistor's limits between two pins, `supply_min` (`io_supply_min` on `bmp280`, `bme280` and `mpu6050`), `temperature` on `dht22`, `bmp280`, `bme280` and `mpu6050`, `supply_max` on `mpu6050`, `ahct125` and `atmega328p`, and every `dc_motor`, `h_bridge`, `ds18b20`, `hc_sr04`, `hc_sr501`, `quadrature_encoder` and `detent_knob` key, which may be left out. Each value is a value object, or `null` for a part that is deliberately unrated. The `ratings` object is required on every kind but `atmega328p`, `esp32`, `esp32s3`, `ssd1306`, `sh1106`, `st7789`, `ili9341`, `gc9a01`, `hd44780`, `hd44780_i2c`, `ws2812`, `max7219`, `op_amp`, `dc_motor`, `h_bridge`, `dht22`, `ds18b20`, `hc_sr04`, `hc_sr501`, `sg90`, `ne555`, `cst816`, `st77916`, `co5300`, `quadrature_encoder`, `voltage_source`, `capacitor`, `potentiometer`, `switch` and `changeover_switch`, where it is optional.

| Kind | Keys | Checked quantity |
| --- | --- | --- |
| `resistor` | `power`, optional `voltage` | `#<part>.p`, and `#<part>.v` (a max voltage limit or the peak of a sounding drive) |
| `potentiometer` | `voltage`, optional | `#<part>.v` (`V(b) - V(a)` across the track) |
| `load_cell` | `voltage`, optional | `#<part>.v` (`V(e_plus) - V(e_minus)` across the excitation pair) |
| `switch` | `current`, `voltage`, optional | `#<part>.i`, and `#<part>.v` (`V(a) - V(b)` across the contact) |
| `h_bridge` | `output_current`, `power`, `vs_voltage`, `vcc_voltage`, `input_voltage`, `input_below_gnd`, `output_margin`, `sense_voltage`, `sense_below_gnd`, optional | the current through `out1` and `out2`, `#<part>.p`, and the voltage at each pin |
| `dc_motor` | `current`, `voltage`, optional | `#<part>.i`, and `#<part>.v` (`V(a) - V(b)` across the terminals) |
| `diode`, `led` | `current`, `power`, optional `reverse_voltage` | `#<part>.i`, `#<part>.p`, and `#<part>.v` (reverse floor) |
| `zener` | `current`, `power` | `#<part>.i`, `#<part>.p` |
| `linear_regulator` | `current`, `power`, optional `input_voltage`, `input_max`, `reverse_voltage` | `#<part>.iout`, `#<part>.p`, `in` over `gnd`, and `out` over `in` |
| `npn`, `pnp` | `current`, `power`, optional `collector_emitter_voltage`, `collector_base_voltage`, `emitter_base_voltage` | `#<part>.ic`, `#<part>.p`, and the first pin's voltage over the second, named `#<part>.pin.<pin>` |
| `nmos`, `pmos` | `current`, `power`, optional `drain_source_voltage`, `gate_source_voltage`, `drain_gate_voltage` | `#<part>.id`, `#<part>.p`, and the first pin's voltage over the second, named `#<part>.pin.<pin>` |
| `voltage_source` | `current` | `#<part>.i` |
| `capacitor` | `reverse_voltage`, optional | pin `a` over pin `b` |
| `op_amp` | optional `supply_voltage`, `supply_min`, `input_voltage`, `input_below_gnd` | `vcc` over `gnd`, and `in_p`/`in_n` over and below `gnd` |
| `analog_temp_sensor` | optional `supply_min`, `supply_max`, `supply_voltage` | `vs` over `gnd`, named `#<part>.pin.vs` |
| `atmega328p` | `pin_current`, `supply_current`, `rail_margin`, `reset_voltage`, `supply_voltage`, optional `supply_min`, `supply_max` | each port pin's current, the current through `VCC` and `GND_8`, and each pin's voltage over `GND_8`, each named `#<part>.pin.<pin>` |
| `esp32`, `esp32s3` | `rail_margin`, `supply_voltage`, optional `supply_min`, `pin_current`, `supply_current`, and on `esp32` `sdio_current` and `sink_current` | each wired GPIO's current, the current through `VCC` and `GND` with the chip's own draw, and `VCC`, each wired GPIO, and `CHIP_PU` when wired, over `GND`, each named `#<part>.pin.<pin>` |
| `bmp280`, `bme280` | `supply_voltage`, `pin_margin`, optional `supply_min`, `io_supply_min`, `temperature` | `VDD`, `VDDIO`, `CSB`, `SDI`, `SCK` and `SDO` voltage over `GND`, each named `#<part>.pin.<pin>`, and the world's temperature, named `#<part>` |
| `mpu6050` | `supply_voltage`, `pin_margin`, optional `supply_min`, `supply_max`, `io_supply_min`, `temperature` | `VDD`, `VLOGIC`, `SCL`, `SDA` and `AD0` voltage over `GND`, each named `#<part>.pin.<pin>`, and the world's temperature, named `#<part>` |
| `ds3231` | `supply_voltage`, `pin_margin`, optional `supply_min`, `supply_max`, `temperature` | `VCC`, `SCL`, `SDA` and `INT` voltage over `GND`, each named `#<part>.pin.<pin>`, and the world's temperature, named `#<part>` |
| `hx711` | optional `supply_min`, `supply_max` | `DVDD` voltage over `AGND`, named `#<part>.pin.DVDD` |
| `neo6m` | `supply_voltage`, `pin_margin`, optional `pin_current`, `supply_min`, `supply_max` | `VCC` and `RXD` voltage over `GND` and the current of `TXD` and `TIMEPULSE`, each named `#<part>.pin.<pin>` |
| `qmi8658` | `supply_voltage`, `pin_margin`, optional `supply_min`, `supply_max`, `io_supply_min`, `temperature` | every pin but `GND`, over `GND`, each named `#<part>.pin.<pin>`, and the world's temperature, named `#<part>` |
| `axp2101` | `vbus_voltage`, `pin_voltage`, `below_ground`, optional `vbus_max`, `temperature` | every pin but `GND`, over `GND`, each named `#<part>.pin.<pin>`, and the world's temperature, named `#<part>` |
| `ssd1306`, `sh1106` | `rail_margin`, `supply_voltage`, optional `supply_min` | `VDD`, `SCL`, `SDA` and `RES` voltage over `VSS`, each named `#<part>.pin.<pin>` |
| `st7789`, `ili9341`, `gc9a01` | `rail_margin`, `supply_voltage`, optional `supply_min` | `VCC`, `CS`, `SCLK`, `DIN`, `DC` and `RST` voltage over `GND`, each named `#<part>.pin.<pin>` |
| `hd44780` | `rail_margin`, `supply_voltage` | `VDD`, `RS`, `RW`, `E` and `D0` to `D7` voltage over `VSS`, each named `#<part>.pin.<pin>` |
| `hd44780_i2c` | `rail_margin`, `supply_voltage`, optional `supply_min` | `VCC`, `SCL` and `SDA` voltage over `GND`, each named `#<part>.pin.<pin>` |
| `ws2812` | `rail_margin`, `supply_voltage`, optional `supply_min` | `VCC` and `DIN` voltage over `GND`, each named `#<part>.pin.<pin>` |
| `hc595` | `pin_current`, `supply_current`, `input_margin`, `output_margin`, optional `supply_min` | each of `QA`–`QH` and `QHp`, the current through `VCC` and `GND`, and each input and output voltage over `GND`, each named `#<part>.pin.<pin>` |
| `ahct125` | `pin_current`, `supply_current`, `rail_margin`, `supply_voltage`, `input_voltage`, optional `supply_min`, `supply_max` | each of `Y1`–`Y4`, the current through `VCC` and `GND`, and every other pin's voltage over `GND`, each named `#<part>.pin.<pin>` |
| `max7219` | `rail_margin`, `supply_voltage`, `input_voltage`, `supply_current`, optional `supply_min` | the current through `VCC` and `GND`, `VCC`, `DIN`, `CLK` and `LOAD` voltage over `GND`, and `DOUT` and `ISET` within `rail_margin` of the rails, each named `#<part>.pin.<pin>` |
| `dht22` | optional `supply_min`, `temperature` | `VCC` over `GND`, named `#<part>.pin.VCC`, and the world's temperature, named `#<part>` |
| `ds18b20` | optional `supply_min`, `supply_max`, `supply_voltage`, `pin_margin`, `temperature` | `VDD` and `DQ` voltage over `GND`, each named `#<part>.pin.<pin>`, and the world's temperature, named `#<part>` |
| `hc_sr04` | optional `supply_min`, `supply_max` | `VCC` over `GND`, named `#<part>.pin.VCC` |
| `hc_sr501` | optional `supply_min`, `supply_max` | `VCC` voltage over `GND`, named `#<part>.pin.VCC` |
| `ir_receiver` | optional `supply_min`, `supply_max`, `supply_voltage`, `pin_margin`, `pin_current` | `VCC` and `OUT` voltage over `GND`, and `OUT` current, each named `#<part>.pin.<pin>` |
| `ir_remote` | none | |
| `sd_card` | optional `rail_margin`, `input_voltage`, `supply_voltage`, `supply_min` | `VCC`, `CS`, `SCLK` and `DI` voltage over `GND`, each named `#<part>.pin.<pin>` |
| `sg90` | optional `supply_min`, `supply_max`, `supply_voltage` | `VCC` over `GND`, named `#<part>.pin.VCC` |
| `relay` | optional `current`, `power`, `contact_current`, `contact_voltage` | `#<part>.i`, `#<part>.p`, and the current through and the voltage across `no` and `nc` over `com`, each named `#<part>.pin.<pin>` |
| `changeover_switch` | `current`, `voltage` | `#<part>.i`, and the voltage across `a` and `b` over `com`, each named `#<part>.pin.<pin>` |
| `cst816`, `cst9217`, `st77916`, `co5300` | optional `supply_min` | `VCC` over `GND`, named `#<part>.pin.VCC` |
| `quadrature_encoder`, `detent_knob` | optional `current`, `voltage` | each closed contact's current, and `A` and `B` over `C`, each named `#<part>.pin.<pin>` |
| `ne555` | optional `supply_min` | `vcc` over `gnd`, named `#<part>.pin.vcc` |
| `current_source`, `inductor`, `spi_replay`, `pulses_replay` | none | |

A `current`, `power`, `pin_current`, `supply_current` or `contact_current` value object may also carry `basis`, the datasheet's basis for the figure, and `"characterized": true` when the figure is the largest load its datasheet characterizes rather than an absolute maximum. `"peak"` bounds each sample. `{ "sustained": { "average": "rms" | "mean", "tau": { "value": <s>, "unit": "s" } } }` bounds a first-order filter of the samples with time constant `tau`: of their squares for `rms`, read back as the root, and of their magnitudes for `mean`. A sustained basis may also carry `peak`, the sheet's peak or surge limit in the rating's unit, such as a diode's IFSM beside its average forward current. Each sample is checked against it as a peak rating. A `tau` or `peak` of 0 or below is `netlist.value` with rule `positive` on `ratings.<key>.basis.sustained.tau` or `.peak`, and a wrong unit is `netlist.unit` on that field. A rating with no `basis` takes its kind's: a `power` is a 10.2 ms `mean`, a `voltage_source`'s `current` and an `atmega328p`'s, an `esp32`'s, an `esp32s3`'s, an `hc595`'s or an `ahct125`'s `pin_current` and `supply_current` are a 10.2 ms `rms`, a `relay`'s `contact_current` is a 10.2 ms `rms`, and every other `current` is a `peak`.

```json
"current": { "value": 0.5, "unit": "A", "basis": { "sustained": { "average": "mean", "tau": { "value": 0.055, "unit": "s" }, "peak": { "value": 5.5, "unit": "A" } } } }
```

`current`, `pin_current` and `supply_current` are in `A`. `power` is in `W`. `rail_margin`, `reset_voltage`, `supply_voltage`, `supply_min`, `io_supply_min` and `reverse_voltage` are in `V`. A rating must be greater than 0, except a capacitor's `reverse_voltage`, which may be 0. A reverse rating of 0 warns on any reverse voltage, and a pin exactly at pin `b` is inside. A missing key, an unknown key, and a missing `ratings` object where it is required are `netlist.syntax`. A wrong unit is `netlist.unit` with field `ratings.<key>`, such as `ratings.current`. A value of 0 or below is `netlist.value` with the same field, except a `reverse_voltage` of 0. A negative `reverse_voltage` is `netlist.value` with rule `non_negative`.

`temperature` is an operating range, `{ "min", "max" }`, each in `degC` and either sign. A wrong unit is `netlist.unit` with field `ratings.temperature.min` or `ratings.temperature.max`, and a `min` above `max` is `netlist.value` rule `above_high` on `ratings.temperature.min`. The run reads the world's `temperature` schedule against it, not a row: each level holds from its change, the level at t = 0 holds from 0, and a level exactly on an end is inside, compared rounded to 3 significant digits. Only the time the part is powered counts. Outside warns [`rating.temperature`](diagnostics.md#ratingtemperature) once per part, and the part keeps running.

```json
"ratings": { "power": { "value": 0.25, "unit": "W" } }
```

A resistor may also carry `voltage`, either as a single positive value object in `V` or as `{ "min", "max" }` in `V`. A single value bounds `|#<part>.v|` continuously in either polarity (floor `-limit`, ceiling `+limit`) on every accepted step; past it warns `rating.voltage`. With `min` and `max`, both are value objects and both are required, with `min` below `max`. A missing `voltage` leaves the voltage unrated. The `min`/`max` window is the peak of a drive that leaves a level under 0.2 V and comes back, which is the peak a square wave puts across the part. A peak outside the window warns `rating.voltage`. A part that stays quiet, including DC, does not. The part still conducts. Compared like every other rating, at 3 significant digits.

```json
"voltage": { "min": { "value": 3.0, "unit": "V" }, "max": { "value": 5.0, "unit": "V" } }
```

The run compares the magnitude of each rated quantity with its rating, each rated pin's voltage with its window, and each chip's supply pin with its `supply_min` (and the `VDDIO` of a `bmp280`, a `bme280` or a `qmi8658`, and `mpu6050`'s `VLOGIC` with `io_supply_min`). A supply at or below 0.1 V over ground is treated as unpowered and stays silent; strictly above 0.1 V and below the minimum warns `rating.supply_low`. A peak rating is compared with each sample. A sustained rating is compared through its filter, which steps exactly over each held sample, `y = x + (y - x) e^(-dt / tau)`. A pulse much shorter than `tau` counts by its share of it, a PWM load by its period's average once the filter settles, and a load held over the rating crosses after `tau ln(x / (x - rating))` for `mean`. Each filter starts at 0 and takes the first step after t = 0, and the operating point at t = 0 is no sample. A value and its rating are compared rounded to 3 significant digits. Going over is a warning, `rating.current`, `rating.power`, `rating.voltage`, `rating.supply_low` or `rating.temperature`, in [diagnostics.md](diagnostics.md). A sustained rating with no `peak` whose latest value is over it before its filter crosses is listed as [over now](diagnostics.md#over-now).

A transistor's limit between two pins is a positive magnitude, the sheet's absolute maximum. `collector_emitter_voltage`, `collector_base_voltage`, `drain_source_voltage` and `drain_gate_voltage` bound the side the transistor blocks, up on an `npn` or `nmos` and down on a `pnp` or `pmos`. `emitter_base_voltage` bounds the reverse of the base junction. `gate_source_voltage` bounds both ways. Every accepted step counts, so an inductive load's kick does. A left out key and `null` both leave the pair unchecked in a netlist, and a part file must write one or the other for each pair. The model has no breakdown, so once a transistor's collector or drain is past its limit, its other pairs give no warning from that kick.

## Sign rules

For every two-terminal part, pin 0 is the first pin listed above.

`i` is the current entering pin 0.

`v` is the voltage of pin 0 minus the voltage of pin 1.

`p` is `v * i`, the power the part absorbs. A source that delivers power has negative `i` and negative `p`.

For a diode or LED, `i` is the current through `Rs`, and `p` includes the power in `Rs`. The junction's internal node is not observed. For a zener, `i` is the current through `series_resistance`, and `p` includes both resistances. Its internal nodes are not observed. In breakdown `i` and `v` are negative.

For a capacitor, `i` is the solved current into pin `a`. For an inductor, `i` is the solved current into pin `a`, through its series resistance and its inductance, and `v` is across both. For a relay, `i` is the coil's current into `coil_a`, and `v` is from `coil_a` to `coil_b`. For a DC motor, `i` is the current into `a`, through the winding and its loss resistance, and `v` is from `a` to `b`, so `p` is the power it takes in, to the shaft and the winding together. For a switch, `i` is `v` over the resistance of the contact on the interval that ends at that time. For a current source, `i` is minus its `current` on the interval that ends at that time, since that current leaves at `p`.

On the divider, `#r1.i` and `#r2.i` are positive, `#r1.p` and `#r2.p` are positive, and `#v1.i` and `#v1.p` are negative. On `packages/engine/tests/circuits/i-divider`, `#i1.i` is -0.001 and `#i1.p` is negative.

For a bipolar transistor, `ib` is the current entering the base pin and `ic` the current entering the collector pin. Each flows through its series resistance, so it includes the capacitors' current. `p` is `(V(collector) - V(emitter)) * ic + (V(base) - V(emitter)) * ib`, the power entering the part at its pins. A bipolar transistor has no `v`, and its internal nodes are not observed. A conducting PNP has negative `ib` and `ic`. On `packages/engine/tests/circuits/npn-led`, `#q1.ib` and `#q1.ic` are positive. On `packages/engine/tests/circuits/pnp-load` they are negative, and `#q1.p` is positive on both.

For an `nmos` or a `pmos`, `id` is the current entering the drain pin. It includes the drain-source capacitor and the gate-drain capacitor. `p` is `(V(drain) - V(source)) * id + (V(gate) - V(source)) * ig`, where `ig` is the current entering the gate pin. The gate current is not a separate ref. At DC the capacitors are open, so `ig` is 0 and `p` is `(V(drain) - V(source)) * id`. A MOSFET has no `v` and no internal node. On `packages/engine/tests/circuits/nmos-led`, `#m1.id` and `#m1.p` are positive. A conducting `pmos` has negative `id` when it sources current into a ground load. On `packages/engine/tests/circuits/pmos-high-side`, `#m1.id` is negative while the switch is on, and `#m1.p` is positive.

A linear regulator has no `i` and no `v`. `iin` is the current entering `in` and `iout` is the current entering `out`. While the part supplies a load, `iout` is negative. `p` is `(V(in) - V(gnd)) * iin + (V(out) - V(gnd)) * iout`. On `packages/engine/tests/circuits/regulator-3v3`, `#u1.iout` is negative and `#u1.p` is positive.

A potentiometer has no `i`, `v`, or `p`. Its pins and nets are observed as every part's are.

## Refs

A ref names one net, part, pin, quantity, or logic signal.

```text
ref      = "#" ( "net." name | "world." world | name [ "." ( quantity | "pin." name | "logic." name ) ] )
quantity = "ib" | "ic" | "id" | "iin" | "iout" | "i" | "v" | "p" | "rpm"
world    = "temperature" | "humidity" | "light" | "pressure"
```

`#<part>.usart.<name>`, such as `#u1.usart.USART0`, is reserved and is not a ref.

| Text | Meaning |
| --- | --- |
| `#net.vout` | Net `vout` |
| `#r1` | Part `r1` |
| `#r1.pin.a` | Pin `a` of `r1` |
| `#r1.pin.p` | Pin `p` of `r1`. Power of `r1` is `#r1.p`. |
| `#r1.i` | Current of `r1` |
| `#r1.v` | Voltage of `r1` |
| `#r1.p` | Power of `r1` |
| `#m1.rpm` | Shaft speed of motor `m1`, in revolutions per minute |
| `#q1.ib` | Base current of transistor `q1` |
| `#q1.ic` | Collector current of transistor `q1` |
| `#m1.id` | Drain current of MOSFET `m1` |
| `#u1.iin` | Current entering `in` of regulator `u1` |
| `#u1.iout` | Current entering `out` of regulator `u1` |
| `#world.light` | The world's `light` |
| `#u1.logic.out` | Logic level of signal `out` of chip `u1` |
| `#k1.logic.contact` | Logic level of the contact of relay `k1` |

These texts parse and format back to the same text. The following texts are rejected.

- `r1`, because the `#` is missing
- `#`, `#net.`, `#r1.pin`, `#r1.pin.`, `#r1.`
- `#net.1vout`, `#1r`, because the name is illegal
- `#r1.x`, `#r1.i.v`

`#net.vout` is a net. `#net` is a part named `net`. `#world.light` is the world's light, and `#world` and `#world.i` are a part named `world`, since no world quantity shares a part quantity's name. `#u1.logic.out` is the level the chip drives on OUT, and `#u1.pin.out` is the pin itself. An NE555's signals are `out`, `reset`, `thres`, and `trig`. A relay's one signal is `contact`, high while the contact is closed. An ATmega328P's are named for its package pins: `PB0` to `PB5`, `PC0` to `PC6`, and `PD0` to `PD7`, each the level that pin reads, and `VCC` while `BODLEVEL` enables brown-out, the level its brown-out detector reads on the supply. `PB6` and `PB7` hold the crystal and have none. `#u1.logic.PB5` is the level PB5 reads, and `#u1.pin.PB5` is the pin itself. An ESP32-S3's are its GPIOs with nets, such as `GPIO21`.

Map keys and diagnostic order use this order: nets, then parts, then pins, then quantities, then world quantities in the table's order, then logic signals. Quantities sort `ib`, `ic`, `id`, `iin`, `iout`, `i`, `v`, `p`, then `rpm`. Names sort by byte order inside one group.

## Version

A version names a set of valid documents and what each one means. A change that keeps every valid document valid, with the same meaning, keeps the version. These keep it:

- a new part kind
- a new waveform kind
- a new analysis
- a new value of a string enum, such as a `frame`
- a rule that accepts more documents than before
- an optional field whose absence keeps an older document's meaning, such as `world`

Every other change bumps it. A new required field on an existing object bumps it, because an unknown field is an error and an older document lacks it.

The engine reads the versions in a list. This engine reads `[1]`. `netlist.version`'s `data.supported` is that list. A document whose `version` is not in the list yields only `netlist.version`. The engine reads an older listed version with that version's own rules, and gives it its old meaning.

Version 0 also gave every value a `source`, where the value came from. The solve never read it, so version 1 drops it. A part file still gives one, as the scene reader checks.
