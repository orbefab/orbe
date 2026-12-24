# Thermometer with an OLED on an ESP32-DevKitC

The OLED shows the temperature a BMP280 reads, and a new reading appears within a second. Both modules plug in beside the board and share two wires, SDA on GPIO32 and SCL on GPIO33. The ESP32 can use almost any pin for I2C, and these two are on the side where the breadboard still has free holes.

```sh
# Rebuild build/ after you change the sketch.
arduino-cli lib install "Adafruit SSD1306@2.5.17" "Adafruit BMP280 Library@3.0.0"
arduino-cli compile --fqbn esp32:esp32:esp32 --output-dir build firmware/thermometer
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
