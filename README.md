# orbe

A hardware simulator for maker projects, driven by the AI agent you already use.

orbe runs your firmware on simulated Arduino and ESP32-S3 boards, so your agent can test a project's circuit and code before you buy parts or build it. orbe checks your agent's work, so the agent does not grade its own design. Your agent drives it from the command line, headless. You can watch the same circuit live in 3D. It works with any agent, on your own subscription. orbe is made by [Orbefab](https://orbefab.com), and its parts and Blocks are at [orbefab.com/orbe](https://orbefab.com/orbe/).

## What orbe checks

orbe runs your firmware on simulated parts and checks your build against each part's datasheet. For the parts and conditions it models, it checks firmware, wiring, power and ratings, and says what failed and why. When a part runs outside its guaranteed range, orbe shows what a typical part does and warns. Past a part's absolute maximum, it warns that the real part may be damaged. Results are for typical parts at room temperature. orbe tells you what it simplified or did not check: on each part's card, next to any result it affects, and on the build sheet before you buy. Parts lists, wiring guides and power summaries orbe writes come from the scene it tested.

### What orbe runs

- Your sketch, compiled for an Arduino Nano, an Arduino Uno, an ESP32-S3 DevKitC-1 or a Guition JC3636K718 round knob display.
- The circuit around it, with its voltages, currents and power.
- Buttons, knobs, LEDs, screens, sensors, servos, motors and relays, with the usual Arduino libraries.
- Wi-Fi on the ESP32-S3, with web and MQTT servers your scene describes.
- Tests your agent writes, so it sees when a change breaks the build.

### What it does not simulate

- Bluetooth, on any board.
- I2S sound, CAN, touch pins and deep sleep on the ESP32-S3.
- The classic ESP32, or any board not named here.
- Your real network or the internet.
- Batteries running down.
- Heat. A part over its power rating gets a warning, and nothing in orbe warms up.
- A case, and whether the build fits in it.

### What to check on the bench

- Which leg is which on the parts you bought, since copies differ.
- The voltage on each power rail, before you connect the rest.
- Each warning and each reading near a limit that orbe lists.
- The upload to the real board, and your own Wi-Fi.
- How warm the parts get, and how long the batteries last.

`orbe search <words>` finds a part or a Block, and [Parts](https://orbefab.com/orbe/parts/) and [Blocks](https://orbefab.com/orbe/blocks/) show them all.

## Install

```sh
curl -fsSL https://orbefab.com/orbe/install.sh | sh
```

It installs `orbe` with the 3D viewer into `~/.local/bin`, on Linux x86_64 and arm64 with glibc 2.35 or newer (Ubuntu 22.04, Debian 12 and later) and macOS arm64. `orbe add`, `orbe search`, `orbe part`, `orbe outdated` and `orbe update` need curl.

orbe counts installs anonymously, with no ID and no IP, on the requests it already makes to the registry. `DO_NOT_TRACK=1` or `ORBE_NO_COUNT=1` turns it off, and [Privacy](https://orbefab.com/orbe/#privacy) lists every value it sends.

## Try it

```sh
mkdir demo && cd demo
orbe add nano-button-led
orbe check scene.jsonc
orbe test
orbe sheet
orbe open --headed
orbe play
orbe close
```

`orbe sheet` prints the build sheet, with the parts to buy, the wiring, the power and what to check on the bench. Your agent can write build instructions with pictures from `orbe facts`, `orbe draw` and `orbe pack`, and `orbe skills get instructions` says how. `orbe render` draws the running session's 3D view into a PNG. `orbe part <id>` prints a part's card. `orbe add` records each part in `orbe.jsonc`, with its version and hash. `orbe outdated` lists newer versions and copies you edited, `orbe update` replaces the copies you did not edit, and `orbe part copy <id> <new-name>` makes a part of your own to change. [Parts of your own](docs/parts.md) says what such a part holds and what orbe promises it.

## Give it to your agent

Paste this to your agent, after what you want to build:

```text
Use orbe to design and test this. Run `orbe skills get core` first.
```

The command prints how to use the `orbe` you installed. To install a small skill that tells your agents to run it:

```sh
npx skills add orbefab/orbe
```

## Contribute

[docs/contributing.md](docs/contributing.md) says how to build `orbe` from source, run the checks, and find your way around the repo.

## License

The code is under MIT OR Apache-2.0, at your option, unless a file says otherwise. The MIT license is [LICENSE-MIT](LICENSE-MIT). The Apache License, Version 2.0 is [LICENSE-APACHE](LICENSE-APACHE). A contribution you submit for inclusion is under the same two licenses, with no other terms.

Block firmware images link Arduino cores and libraries under their own licenses. Each Block's `firmware/NOTICE` lists them.
