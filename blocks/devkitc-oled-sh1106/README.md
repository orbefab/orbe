# Hello on a 1.3 inch SH1106 OLED with a DevKitC-1

The sketch uses Adafruit SH110X 2.1.15 and Adafruit GFX 1.13.0 to draw a frame, the word Hello and a filled circle. The module plugs into the breadboard and runs from the DevKitC-1's 5V through its own 3.3 V regulator, with SDA to GPIO8 and SCL to GPIO9.

`tests/hello.screen` holds what the glass shows, and `orbe get @oled` prints the same rows.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/hello` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
