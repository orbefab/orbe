# Scrolling text on a 4-in-1 MAX7219 LED matrix

The sketch scrolls `ORBE` across the 4-in-1 module with MD_Parola 3.7.7 and MD_MAX72XX 3.5.1 (`FC16_HW`) over hardware SPI, with D11 to DIN, D13 to CLK and D10 to CS. `orbe get @matrix` prints all four tiles as one 32 x 8 bitmap, and `tests/scroll.test` checks two frames 200 ms apart.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/scroll` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
