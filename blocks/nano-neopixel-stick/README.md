# Rainbow on a NeoPixel stick

The sketch uses Adafruit NeoPixel 1.15.5 to move a rainbow along the 8-pixel stick, one pixel every 800 ms. D6 drives DIN through a 470 ohm resistor.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/rainbow` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
