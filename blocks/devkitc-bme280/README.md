# BME280 temperature, humidity and pressure on a DevKitC-1

A GY-BME280-3.3 module takes VCC from the board's 3V3, and its SDA and SCL go to GPIO8 and GPIO9, Wire's default pins on this board. The sketch is Adafruit BME280's stock example, set to address 0x76, and it prints temperature, pressure, altitude and humidity every second.

`orbe set temperature 30`, `orbe set humidity 60` or `orbe set pressure 98000` changes the air, and the next reading shows it.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/bme280` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
