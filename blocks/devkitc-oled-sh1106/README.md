# Hello on a 1.3 inch SH1106 OLED with a DevKitC-1

The sketch uses Adafruit SH110X 2.1.15 and Adafruit GFX 1.13.0 to draw a frame, the word Hello and a filled circle. The module runs from 3V3 with SDA (DIN) to GPIO8 and SCL (CLK) to GPIO9, the breadboard holds its pull-ups, which the module lacks, and GPIO4 drives RES.

`tests/hello.screen` holds what the glass shows, and `orbe get @oled` prints the same rows.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
