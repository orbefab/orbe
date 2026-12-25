# orbe

orbe is a free, open source simulator for Arduino and ESP32-S3 projects. Your AI agent runs it from the command line to test the firmware and the wiring before you build. You can watch the circuit run in 3D in your browser.

It works with any agent that can run commands. The parts and the example circuits, called Blocks, are at [orbefab.com/orbe](https://orbefab.com/orbe/).

## What orbe checks

orbe runs your firmware on a simulated board with the rest of the circuit. It compares voltages and currents with each part's datasheet, and finds wiring mistakes such as a missing ground. It runs Arduino Nano and Uno boards, and ESP32-S3 boards and devices with Wi-Fi. [Parts](https://orbefab.com/orbe/parts/) lists them all.

`orbe search <words>` finds a part or a [Block](https://orbefab.com/orbe/blocks/).

## Install

```sh
curl -fsSL https://orbefab.com/orbe/install.sh | sh
```

It installs `orbe` with the 3D viewer into `~/.local/bin`, on Linux x86_64 and arm64 with glibc 2.35 or newer (Ubuntu 22.04, Debian 12 and later) and macOS arm64. `orbe add`, `orbe search`, `orbe part`, `orbe blocks`, `orbe outdated` and `orbe update` need curl.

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

| Command | What it does |
| --- | --- |
| `orbe part <id>` | Prints a part's pins, ratings and what orbe does not simulate |
| `orbe sheet` | Prints the parts to buy, the wiring, the power and what to check on the bench |
| `orbe facts`, `orbe draw`, `orbe pack` | Give your agent the facts and pictures for build instructions, and pack them into one file |
| `orbe render` | Saves a 3D picture of the running circuit as a PNG |
| `orbe outdated` | Lists parts with a newer version, and copies you edited |
| `orbe update` | Updates the parts you did not edit |
| `orbe part copy <id> <new-name>` | Copies a part so you can change it. See [Parts of your own](docs/parts.md). |

`orbe add` records each part's version and hash in `orbe.jsonc`.

## Give it to your agent

Tell your agent what you want to build, then paste this. The command prints how to use the orbe you installed.

```text
Use orbe to design and test this. Run `orbe skills get core` first.
```

To install a small skill that tells your agents to run that command:

```sh
npx skills add orbefab/orbe
```

Or add the orbe plugin to Claude Code or Codex with its line below, and use either the plugin or `npx skills add`, not both.

```sh
claude plugin install orbe --marketplace orbefab/orbe
codex plugin marketplace add orbefab/orbe && codex plugin add orbe@orbefab
```

## Docs and contributing

- [What orbe does not simulate yet](docs/limits.md)
- [Building orbe from source, and contributing](docs/contributing.md)

## License

The code is under MIT OR Apache-2.0, at your option, unless a file says otherwise. The MIT license is [LICENSE-MIT](LICENSE-MIT). The Apache License, Version 2.0 is [LICENSE-APACHE](LICENSE-APACHE). A contribution you submit for inclusion is under the same two licenses, with no other terms.

Block firmware images link Arduino cores and libraries under their own licenses. Each Block's `firmware/NOTICE` lists them.
