# KY-040 rotary encoder on a DevKitC-1

The module runs from 3V3, with CLK on GPIO4, DT on GPIO5 and SW on GPIO6 with `INPUT_PULLUP`, since the board pulls up only CLK and DT. The ESP32-S3's pulse counter counts each change of CLK, clockwise up. The sketch prints `count=<n> btn=<0|1>` at 115200 baud on every change and zeroes the count on a press.

One click is one count in orbe and two on most boards sold. If yours gives two, print `count / 2`.

`orbe set @enc.detents 3` turns the knob three detents clockwise and `orbe press @enc.sw` presses it.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/encoder
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
