# KY-040 rotary encoder on a Nano

The module runs from 5 V, with CLK on D2, DT on D3 and SW on D4 with `INPUT_PULLUP`, since the board pulls up only CLK and DT. The sketch uses no library. It counts each change of CLK, clockwise up, prints `count=<n> btn=<0|1>` at 115200 baud on every change, and on a press zeroes the count and lights the L LED.

One click is one count in orbe and two on most boards sold. If yours gives two, print `count / 2`.

`orbe set @enc.detents 3` turns the knob three detents clockwise and `orbe press @enc.sw` presses it.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/encoder
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
