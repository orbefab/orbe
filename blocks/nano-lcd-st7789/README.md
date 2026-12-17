# Colour squares on a 1.3 inch ST7789 TFT

The sketch uses Adafruit ST7789 1.12.0 and Adafruit GFX 1.13.0 to clear the 240 x 240 glass and draw red, green and blue squares and the word Hello. The module runs from the Nano's 5V, wired as Waveshare's Arduino table has it, with DIN on D11, CLK on D13, CS on D10, DC on D7, RST on D8 and BL on D9.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/hello` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
