# Plant light on a clock

A DS3231 module keeps the time, and the relay turns the lamp on from 07:00 to 21:00. Change `ON_HOUR` and `OFF_HOUR` in the sketch. It uses RTClib 2.1.4 and LiquidCrystal_I2C 2.0.0.

A new module shows `Set the clock`. Send the time once from the Serial Monitor at 9600 baud, as `2026-03-14T06:59:55`.

The module charges its CR2032 at 5 V, which can make the cell leak, so take off the small resistor beside the glass diode. The LED stands in for a low-voltage lamp.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/plant-light
```
