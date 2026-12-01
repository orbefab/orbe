# Hello on a 16x2 parallel LCD

The sketch is the unchanged `HelloWorld` example of LiquidCrystal 1.0.7, which prints `hello, world!` and the seconds since reset. RS goes to D12, E to D11 and D4 to D7 to D5 to D2, with R/W tied to ground.

A 10k trimmer across 5V and ground sets V0 for contrast, and 220 ohm from 5V lights the backlight. `orbe set @trim.position 0.9` turns the contrast down until the glass goes blank.

Check it with `orbe check scene.jsonc`, lint it with `orbe lint scene.jsonc`, and run its tests with `orbe test`.
