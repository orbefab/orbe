Firmware the `orbe test` tests load in place of the first target's `button.ino.hex`. Each `<name>.hex` is the `<name>.ino.hex` that `arduino-cli compile --fqbn arduino:avr:nano --output-dir build <name>` writes for the `<name>.ino` beside it.

- `pulse` sets D13 high for 50 us at 10 ms, then leaves it low.
- `flood` prints `ready`, then a 36-character line forever, at 115200 baud.
- `fake_warning` prints `warning[fake] nano.D9 is on fire` forever, at 115200 baud.
- `utf8` prints `café ok` at 115200 baud.
- `amp` prints `I=0.25 A` at 115200 baud.
- `split` prints forty `é`, then `|bad\xff\xfe|`, then the first two bytes of `€` at 115200 baud. After 20 ms it prints the third byte and ` done`.
- `seg_dim` shows 8 on segments a to g, on D2 to D8, and runs `analogWrite(10, 200)` on the common cathode at D10.
- `seg_mux` counts 0 to 9 on D2 to D8, each digit for 20 frames of 10 ms, with the common cathode on D10 low for 2.5 ms of each frame.
- `seg_count` shows each digit 0 to 9 on D2 to D8 for 100 ms with dp on D9 off, then 100 ms with dp on, then dp alone for 100 ms. D11 low drives each segment low, for a common-anode display.
- `stack` prints `start` at 115200 baud, then recurses 200 deep with 32 bytes at each level, so its stack runs out of RAM into the I/O registers.
- `ram_full` prints `start` at 115200 baud, then every 10 ms the sum of an array of 950 ints on its stack, which covers the sketch's own variables.
- `greet_left` and `greet_right` print `hello from left` and `hello from right` at 9600 baud, for two boards that print at once.
- `drive` runs a motor through half an L298, IN1 on D8, IN2 on D7 and ENA on D9: 300 ms forward, 300 ms at half duty, 200 ms forward, a 200 ms brake, 300 ms forward, a 200 ms coast, 300 ms reverse, then off.
- `waste` holds D7 high while it takes 400 square roots, then turns D13 over and waits 5 ms, forever. `waste.elf` is the build's `waste.ino.elf`, compiled with `-fdebug-prefix-map` so that it names no folder of the computer that built it.
- `names` runs functions of the same name in two classes and with two kinds of argument, a lambda that turns D13 over, and one that calls a library 40 deep. `names.elf` is built as `waste.elf` is.
