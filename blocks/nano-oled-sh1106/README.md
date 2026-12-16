# Hello on a 1.3 inch SH1106 OLED

The sketch uses Adafruit SH110X 2.1.15 and Adafruit GFX 1.13.0 to draw a frame, the word Hello and a filled circle, and turns off the Nano's internal I2C pull-ups so they cannot lift the module's 3.3 V rail. The module plugs into the breadboard, with SCL to A5 and SDA to A4, and runs from the Nano's 5V through its own 3.3 V regulator.

`tests/hello.screen` holds what the glass shows, and `orbe get @oled` prints the same rows.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
