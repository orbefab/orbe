# Button and LED on an ESP32-DevKitC

Each press of the button turns the LED on or off. The button ties GPIO27 to ground, and the chip's own pull-up holds that pin high while it is open. GPIO26 drives the LED through 220 ohm.

```sh
# Rebuild build/ after you change the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32 --output-dir build firmware/button
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
