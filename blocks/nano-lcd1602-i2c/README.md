# Hello on a 16x2 I2C LCD

The sketch uses LiquidCrystal_I2C 2.0.0 to turn on the backlight and print `Hello` and `orbe 16x2 LCD` on the two lines. The module's 4-pin header runs to GND, 5V, A4 (SDA) and A5 (SCL).

`orbe get @lcd.text` prints the two lines.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/hello` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc`, lint it with `orbe lint scene.jsonc`, and run its tests with `orbe test`.
