# orbe

A hardware simulator for maker projects, driven by the AI agent you already use.

orbe runs your firmware on simulated Arduino and ESP32-S3 boards, so your agent can test a project's circuit and code before you buy parts or build it. orbe checks your agent's work, so the agent does not grade its own design. Your agent drives it from the command line, headless. You can watch the same circuit live in 3D. It works with any agent, on your own subscription. orbe is made by [Orbefab](https://orbefab.com), and its parts and Blocks are at [orbefab.com/orbe](https://orbefab.com/orbe/).

It runs the Arduino Nano, the Arduino Uno, the ESP32-S3 DevKitC-1 and the Guition JC3636K718 round knob display. `orbe add knob-dial` draws a dial with LVGL on the knob's round screen.

The ESP32-S3 joins Wi-Fi on a network the scene describes: an access point, DHCP, DNS, SNTP time, HTTP and HTTPS servers, and an MQTT broker. `orbe add devkitc-wifi-mqtt-relay` switches a relay from MQTT, and `orbe skills get wifi` says how.

A DC motor's winding, back-EMF, inertia and friction are solved with the circuit. `orbe add nano-dc-motor-mosfet` sets a motor's speed by PWM through a MOSFET, and reads its inrush, its flyback and its rpm.

A 1.3 inch ST7789 colour TFT takes the stock Adafruit ST7789 library on hardware SPI. `orbe add nano-lcd-st7789` draws coloured squares and a word on it from a Nano, and `orbe add devkitc-lcd-st7789` does the same from a DevKitC-1.

A BME280 module reads temperature, humidity and pressure with the stock Adafruit BME280 library. `orbe add devkitc-bme280` prints all three from a DevKitC-1, and `orbe set humidity 60` changes what it prints.

The common 4-pin 1.3 inch SH1106 OLED module takes the stock Adafruit SH110X library on I2C. `orbe add nano-oled-sh1106` draws a frame, a word and a circle on it from a Nano, and `orbe add devkitc-oled-sh1106` does the same from a DevKitC-1.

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

`orbe sheet` prints the build sheet, with the parts to buy, the wiring, the power and what to check on the bench. Your agent can write build instructions with pictures from `orbe facts`, `orbe draw` and `orbe pack`, and `orbe skills get instructions` says how. `orbe render` draws the running session's 3D view into a PNG. `orbe search <words>` finds parts, and `orbe part <id>` prints one. `orbe add` records each part in `orbe.jsonc`, with its version and hash. `orbe outdated` lists newer versions and copies you edited, `orbe update` replaces the copies you did not edit, and `orbe part copy <id> <new-name>` makes a part of your own to change. [Parts of your own](docs/parts.md) says what such a part holds and what orbe promises it.

## Give it to your agent

```sh
orbe skills get core
```

That prints how an agent uses `orbe`, for the version installed. To install a small skill that tells your agents to run it:

```sh
npx skills add orbefab/orbe
```

## Contribute

[docs/contributing.md](docs/contributing.md) says how to build `orbe` from source, run the checks, and find your way around the repo.

## License

The code is under MIT OR Apache-2.0, at your option, unless a file says otherwise. The MIT license is [LICENSE-MIT](LICENSE-MIT). The Apache License, Version 2.0 is [LICENSE-APACHE](LICENSE-APACHE). A contribution you submit for inclusion is under the same two licenses, with no other terms.

Block firmware images link Arduino cores and libraries under their own licenses. Each Block's `firmware/NOTICE` lists them.
