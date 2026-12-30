# Kitchen scale

A 5 kg load cell and HX711 amplifier weigh up to 5 kg on a 16 x 2 LCD, with a tare button on D2. The sketch uses HX711 0.7.5 and LiquidCrystal_I2C 2.0.0.

Put a known weight on the scale, divide the raw reading change by its grams, and set `COUNTS_PER_GRAM` in the sketch. On MH-marked boards check E- to GND reads about 0 ohm, and if weights read negative swap the green and white wires or negate `COUNTS_PER_GRAM`.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/kitchen-scale
```
