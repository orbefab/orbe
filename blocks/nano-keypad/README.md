# 4x4 membrane keypad on a Nano

Rows R1 to R4 go to D11 to D8, and columns C1 to C4 go to D5 to D2. The sketch runs the Arduino Keypad library 3.1.1, prints `key=<char>` at 115200 baud for each press, and lights the L LED while a key is held.

`orbe press @pad.k1` and `orbe release @pad.k1` press and release a key from the CLI.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/keypad` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
