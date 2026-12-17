# Hello on a 1.3 inch SH1106 OLED

The sketch uses Adafruit SH110X 2.1.15 and Adafruit GFX 1.13.0 to draw a frame, the word Hello and a filled circle. The module runs from the Nano's 5V, with SCL to A5 and SDA to A4.

It warns `rating.voltage` at start, as a real board would. The Nano's internal 5 V pull-ups lift the module's 3.3 V rail to about 4 V until the panel wakes. To avoid it, turn them off with `digitalWrite(SDA, LOW)` and `digitalWrite(SCL, LOW)` right after `Wire.begin()`. The library calls it inside `display.begin()`, so do that in an override of the display's `startWrite()`.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/hello` with the libraries `firmware/NOTICE` names.

Run its tests with `orbe test`.
