# Thermometer with an OLED on an ESP32-DevKitC

The OLED shows the temperature a BMP280 reads, and a new reading appears within a second. Both modules share two wires, SDA on GPIO21 and SCL on GPIO22. The board lies on its back beside the breadboard, because plugged in it would cover either those two pins or its 3V3 pin. Use jumpers with a socket at one end: 3V3 and GND are the two corner pins beside the antenna, and counting from that GND, GPIO22 is the third pin and GPIO21 the sixth.

```sh
# Rebuild build/ after you change the sketch.
arduino-cli lib install "Adafruit SSD1306@2.5.17" "Adafruit BMP280 Library@3.0.0"
arduino-cli compile --fqbn esp32:esp32:esp32 --output-dir build firmware/thermometer
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
