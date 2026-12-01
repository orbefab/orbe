# Hello on a 0.96 inch OLED

The sketch uses Adafruit SSD1306 2.5.17 and Adafruit GFX 1.13.0 to draw a frame, the word Hello and a filled circle. The module plugs into the breadboard, with SCL to A5 and SDA to A4.

`tests/hello.screen` holds what the glass shows, and `orbe get @oled` prints the same rows.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
