# Colour squares on a 1.3 inch ST7789 TFT with a DevKitC-1

The sketch uses Adafruit ST7789 1.12.0 and Adafruit GFX 1.13.0 to clear the 240 x 240 glass and draw red, green and blue squares and the word Hello. The module runs from 3V3 on SPI2, with DIN on GPIO11, CLK on GPIO12 and CS on GPIO10, which the library drives as a GPIO, and DC, RST and BL on GPIO4, GPIO5 and GPIO6.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/hello` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
