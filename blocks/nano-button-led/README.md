# Button and LED on a Nano

A 10k pull-down holds D2 low while the button is open, and a 220 ohm resistor sets the LED's current. The sketch lights the LED on D13 while the button is pressed.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/button` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
