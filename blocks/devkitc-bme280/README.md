# BME280 temperature, humidity and pressure on a DevKitC-1

A BME280 module takes VIN from the board's 3V3, and its SDA and SCL go to GPIO8 and GPIO9, Wire's default pins on this board. The sketch is Adafruit BME280's stock example, set to address 0x76, and it prints temperature, pressure, altitude and humidity every second.

`orbe set temperature 30`, `orbe set humidity 60` or `orbe set pressure 98000` changes the air, and the next reading shows it.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
