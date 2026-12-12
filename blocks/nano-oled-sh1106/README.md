# Hello on a 1.3 inch SH1106 OLED

The sketch uses Adafruit SH110X 2.1.15 and Adafruit GFX 1.13.0 to draw a frame, the word Hello and a filled circle. The module runs from the Nano's 3V3 with SDA (DIN) to A4 and SCL (CLK) to A5, and the breadboard holds its pull-ups and the RC on RES, which the module lacks.

`tests/hello.screen` holds what the glass shows, and `orbe get @oled` prints the same rows.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
