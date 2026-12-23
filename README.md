# orbe

A hardware simulator for maker projects, driven by the AI agent you already use.

orbe runs your firmware on simulated Arduino and ESP32-S3 boards, so your agent can test a project's circuit and code before you buy parts or build it. orbe checks your agent's work, so the agent does not grade its own design. Your agent drives it from the command line, headless. You can watch the same circuit live in 3D. It works with any agent, on your own subscription. orbe is made by [Orbefab](https://orbefab.com), and its parts and Blocks are at [orbefab.com/orbe](https://orbefab.com/orbe/).

## What orbe checks

orbe runs your firmware on simulated parts and checks the build against each part's datasheet. It checks the firmware, the wiring, the power and the parts' limits, and says what failed and why. It runs Arduino Nano and Uno boards, and ESP32-S3 boards and devices, with Wi-Fi on the ESP32-S3. [Parts](https://orbefab.com/orbe/parts/) lists them all.

`orbe search <words>` finds a part or a [Block](https://orbefab.com/orbe/blocks/).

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

Put your idea in place of `<idea>`, then give this message to your AI agent.

```text
I want to build <idea>.
Use orbe to design and test it before I buy parts.
If orbe is not installed, run: curl -fsSL https://orbefab.com/orbe/install.sh | sh
Then run `orbe skills get core` and follow it.
```

To install a small skill that tells your agents to run that command:

```sh
npx skills add orbefab/orbe
```

## Docs and contributing

[What orbe does not simulate yet](docs/limits.md) says what is left to check on the real build.

[docs/contributing.md](docs/contributing.md) says how to build `orbe` from source, run the checks, and find your way around the repo.

## License

The code is under MIT OR Apache-2.0, at your option, unless a file says otherwise. The MIT license is [LICENSE-MIT](LICENSE-MIT). The Apache License, Version 2.0 is [LICENSE-APACHE](LICENSE-APACHE). A contribution you submit for inclusion is under the same two licenses, with no other terms.

Block firmware images link Arduino cores and libraries under their own licenses. Each Block's `firmware/NOTICE` lists them.
