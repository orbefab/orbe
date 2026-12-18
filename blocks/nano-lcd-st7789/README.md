# Colour squares on a 1.3 inch ST7789 TFT

The sketch uses Adafruit ST7789 1.12.0 and Adafruit GFX 1.13.0 to draw red, green and blue squares and the word Hello. The module runs from the Nano's 5V, with DIN on D11, CLK on D13, CS on D10, DC on D7, RST on D8 and BL on D9.

Waveshare documents this 5 V wiring, but the module has no regulator and its panel's VDD is rated 4.6 V, so orbe warns on `lcd.VCC` and the backlight current. To stay in spec, feed VCC from a 3.3 V, 50 mA supply, tie CS to GND and RST to 3.3 V, and put 1k and 2k dividers on DIN, CLK and DC.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/hello
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
