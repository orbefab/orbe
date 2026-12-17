# Smiley on a MAX7219 8 x 8 LED matrix

The sketch uses LedControl 1.0.6 on D11 (DIN), D13 (CLK) and D10 (CS) to wake the MAX7219, set intensity 8 and draw a smiley. `tests/matrix.screen` holds the pattern, and `orbe get @matrix` prints the same rows.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/matrix` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
