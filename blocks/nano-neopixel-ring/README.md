# Rainbow on a 16-pixel NeoPixel ring

The sketch uses Adafruit NeoPixel 1.15.5 to turn a rainbow around the 16-pixel ring, one pixel every 300 ms. D6 drives DIN through a 470 ohm resistor.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/ring` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
