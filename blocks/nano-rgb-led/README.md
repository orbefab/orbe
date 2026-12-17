# RGB LED colour mixing on a Nano

D9 drives the red die through 220 ohm, D10 and D11 drive green and blue through 150 ohm each, and the common cathode goes to ground. The sketch cycles through red, orange, green, cyan, blue and magenta with PWM, holding each for 400 ms.

`orbe get @rgb.red` reads one die.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/rgb` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
