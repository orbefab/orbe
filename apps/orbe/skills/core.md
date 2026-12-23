# orbe

orbe simulates a circuit and the firmware on its microcontroller. This text is from the `orbe` you have installed. `orbe <command> --help` shows one command. `orbe blocks` and `orbe search <words>` browse Blocks and parts.

## Rules

- For a part, run `orbe part <id>`. It prints the pins, params, ratings and what it does not simulate.
- If orbe cannot simulate or check what was asked, stop and say what is not simulated and why. A test that checks only text the firmware prints about itself does not prove the circuit works. Expect a pin, an LED or another output.
- Keep one session. `orbe open` again reloads the scene and firmware, restarts at t = 0 and keeps the address. It starts a fresh chip with EEPROM erased to 0xFF, while a reset or power cut inside the session keeps EEPROM. Never `orbe close` and reopen to refresh or to restart. The address holds a local key, so give it only to this machine's user.
- Quote only numbers orbe printed. Never invent a count, a current or a reading.
- Never design a damage case, a part past its absolute maximum, unasked. When the scene holds one, say so first, with the fix.
- Never change the circuit or the firmware to make orbe faster.
- Add an `accept` only for a choice the maker made, with their reason. Never to pass a test.

## Commands and the check loop

`orbe add <id>…` installs a part. To change a part, run `orbe part copy <id> <name>` first. `orbe add <block>` in an empty folder writes a Block's scene, firmware and a test that already work. Start from one only when it is close and the user did not ask to build from parts, and say which Block you changed. `orbe open` starts a session at t = 0, paused. Drive it with `step`, `press`, `release`, `set`, `get`, `expect` and `snapshot`. Save repeatable checks as `tests/<name>.test`. `orbe test` ends with the build verdict. Run `orbe sheet` before the user buys parts. When the build passes and a person will build it, load `orbe skills get instructions`, make the build instructions, and hand over the page's path with the parts to buy.

| Change | Check with | What a clean check does not establish |
| --- | --- | --- |
| Scene or layout | `orbe check`, then `orbe lint`. `orbe nets` lists each net and its pins. | What the firmware does |
| Firmware | Rebuild, `orbe open`, then `step`, `get` and `expect`, or `orbe test` | The layout, or a pin or peripheral listed as not simulated |
| Live demo | `orbe open --headed`. Add `--no-browser` only in a script, a remote shell or an app with its own viewer. | The layout, unless you can see the page |

Run `orbe open --headed` once when someone will watch the page, as `orbe skills get testing` says.
Before hand-back, run `orbe play` and paste the address if a page is open, else run `orbe close`. Leave no background loop running.

## Worked example

A button on D2 lights an LED on D13 of a Nano on a breadboard. A board's sockets hold no supply, so a USB cable mated into its socket powers it, as `usb` does here. The folder holds `scene.jsonc`, the sketch from `orbe skills get arduino`, `build/button.ino.hex` and `tests/button.test`.

```jsonc scene.jsonc
{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-400" },
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" }, // USB power, plugged into the Nano
    "btn1": { "type": "tactile-switch-6mm" },
    "r2": { "type": "resistor-axial", "resistance": "10k" }, // pulls D2 low while open
    "r1": { "type": "resistor-axial", "resistance": "220" }, // keeps led1 under its rating
    "led1": { "type": "led-5mm" },
  },
  "layout": {
    "bb": { "at": [0, 0, 0] },
    "nano": { "on": { "D13": "bb.d1" } },
    "usb": { "mate": "nano.usb" },
    "btn1": { "on": { "a": "bb.f22" }, "rotate": [0, 0, 90] },
    "r2": { "on": { "a": "bb.b22" }, "rotate": [0, 0, -90] },
    "r1": { "on": { "a": "bb.d25" } },
    "led1": { "on": { "anode": "bb.c29" } },
  },
  "wires": [
    ["bb.a12", "bb.W11"], // 5V to the + rail
    ["bb.a14", "bb.X14"], // GND to the - rail
    ["bb.a20", "bb.W20"],
    ["bb.j11", "bb.j22"],
    ["bb.c1", "bb.c25"],
    ["bb.a30", "bb.X29"],
  ],
}
```

```text tests/button.test
# Pressing the button lights the LED, and releasing it turns the LED off.
open
step 100ms
expect @led1 off
press @btn1
step --until @led1 lit --timeout 50ms
expect @nano.D13 high
release @btn1
step 50ms
expect @led1 off
expect no diagnostics
```

```console
$ orbe check scene.jsonc
scene.jsonc:4:21: error[part_missing]: part `breadboard-400` is not in parts/
...
  hint: run `orbe add breadboard-400 led-5mm nano-board resistor-axial tactile-switch-6mm usb-cable-mini-b`
...
$ orbe add breadboard-400 led-5mm nano-board resistor-axial tactile-switch-6mm usb-cable-mini-b
...
wrote parts/led-5mm 0.3.4
...
$ orbe check scene.jsonc
scene.jsonc: ok, 7 scene parts, expanding to 23 engine parts, 36 nets, ground GND
no build problem before a run; `orbe test` judges the run
$ orbe lint scene.jsonc
scene.jsonc: no warnings
$ orbe open
opened scene.jsonc at t=0: bb, nano, usb, btn1, r2, r1, led1 (7 scene parts, expanding to 23 engine parts, 36 nets)
$ orbe step 100ms
t=100ms (from 0s)
...
$ orbe press @btn1
pressed btn1 at t=100ms; reads show it after t=100ms
$ orbe step --until @led1 lit --timeout 50ms
t=106ms (from 100ms), @led1 lit by 106ms
...
  edges  nano.D2 3 (now high), nano.D13 3 (now high); `--edges` lists them
...
$ orbe test
PASS tests/button.test (scene.jsonc)
1 passed, 0 failed
Build scene.jsonc: clean, 156ms simulated
...
$ orbe close
closed at t=106ms; this session saw no warnings
```

A ref starts with `@`. `@led1` is a part (`lit`, `dim` or `off`, plus `i`, `v` and `p`). `@led1.i` is one quantity of a part, the `<ref>.<quantity>` form. `@nano.D13` is a pin (`high` or `low` only when a chip pin is on that net, plus the voltage). A ref can name a part inside a part, as `@nano.mcu.PB5`, a pin of the chip that `orbe part nano-board` lists as `mcu`. Quote `<` and `>` in a shell, as `orbe expect @led1.i '>' 5mA`. Time moves only in `step` or `play`. A read is from just before that time, so step after an input. `step --until` waits 10s unless you pass `--timeout`.

## Troubleshooting

An error prints `error[<code>]: <message>` and usually a `hint:`. Do what the hint says. Exit codes: 0 ok, 1 a failed check, `expect` or command, 2 a usage error, 3 a file or system error. `--json` puts the same code in the envelope. Load `orbe skills get testing` for a session code not below.

| You see | What to do |
| --- | --- |
| `error[part_missing]` | Run the `orbe add` in the hint. |
| `error[firmware_missing]` | Build the firmware, or fix the path. It starts from the scene's folder. |
| `error[unknown_ref]` | The hint lists what exists. |
| `error[expect_failed]` | Compare `actual`. Fix the circuit or the firmware. |
| `error[until_timeout]` | Compare `actual`, or step longer. |
| `error[no_session]` | Nothing is open under this name. Run the `orbe open` in the hint. |
| `warning[rating.<kind>]`, such as `warning[rating.current]` | A part or a pin went past its rating. If a warning is past a part's absolute maximum, tell the user first, with the fix. Load `orbe skills get scenes`. |
| `warning[chip.floating_input]` | An input nothing drives. Add a pull-down, or use `INPUT_PULLUP` to GND. Load `orbe skills get arduino`. |
| `warning[scene.no_supply]` | The board has no power, so its firmware does not run. Mate the cable the hint names, or wire a supply. |

## Load more when you need it

| Load | When you need |
| --- | --- |
| `orbe skills get arduino` | Nano or Uno firmware, or its chip's warnings |
| `orbe skills get esp32` | ESP32-S3 firmware for an `esp32s3-devkitc-1` or a `jc3636k718`, or the chip's warnings |
| `orbe skills get scenes` | A scene key, `world`, layout and seating, the copy in `parts/`, a rating, or what is not simulated |
| `orbe skills get parts` | A part orbe does not have, or a part you change |
| `orbe skills get testing` | A test file, when a step or a set lands, a session, the page, or a session error |
| `orbe skills get wifi` | A board on Wi-Fi, the scene's `network`, its servers and what they saw |
| `orbe skills get instructions` | Build instructions, with pictures, for a person to build the real circuit |
