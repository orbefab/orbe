# KY-040 rotary encoder on a Nano

The module runs from 5 V, CLK goes to D2, DT to D3 and SW to D4 with `INPUT_PULLUP`, since the board pulls up only CLK and DT. The sketch uses no library: each change of CLK is one detent, counted up when DT then differs from CLK, so clockwise counts up, and it prints `count=<n> btn=<0|1>` at 115200 baud on every change, zeroing the count and lighting the L LED on a press.

`orbe set @enc.detents 3` turns the knob three detents clockwise and `orbe press @enc.sw` presses it.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/encoder` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
