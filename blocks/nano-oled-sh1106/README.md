# Hello on a 1.3 inch SH1106 OLED

The sketch uses Adafruit SH110X 2.1.15 and Adafruit GFX 1.13.0 to draw a frame, the word Hello and a filled circle. The module runs from the Nano's 5V, with SCL to A5 and SDA to A4. It turns the Nano's internal pull-ups off in the display's `startWrite()`, so the module's own pull-ups hold the bus at 3.3 V.

The usual sketch leaves them on, and orbe warns `rating.voltage` on the SH1106's VDD and RES as they lift the module's 3.3 V rail to about 4 V. The display still lights, but each start runs the panel past its 3.6 V rating.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/hello
```

Run its tests with `orbe test`.
