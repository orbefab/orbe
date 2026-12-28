# Battery sensor that sleeps on an ESP32-DevKitC

Every ten minutes the ESP32 wakes, reads a BME280, posts temperature and humidity over Wi-Fi and goes back to deep sleep. Four AA cells feed the board's 5V pin, so take the pack off before you plug in USB. Asleep, orbe measures 7.2 mA for the whole board: 5 mA in the regulator, 2.1 mA in the power LED and 0.01 mA in the ESP32. The real board's USB chip adds its own current, so the cells last days, and a board made for batteries runs the same sketch far longer.

```sh
# Rebuild build/ after you put your own network and server in the sketch.
arduino-cli lib install "Adafruit BME280 Library@2.3.0"
arduino-cli compile --fqbn esp32:esp32:esp32 --output-dir build firmware/sleeper
```

`orbe skills get wifi` says what the scene's `network` runs, and `orbe test` runs the tests.
