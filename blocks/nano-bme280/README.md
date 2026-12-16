# BME280 temperature, humidity and pressure on a Nano

A BME280 module takes VIN from the Nano's 5V and talks I2C on A4 (SDA) and A5 (SCL), with its own 3.3 V regulator and level shifters. The sketch is Adafruit BME280's stock example, set to address 0x76, and it prints temperature, pressure, altitude and humidity every second.

`orbe set temperature 30`, `orbe set humidity 60` or `orbe set pressure 98000` changes the air, and the next reading shows it.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
