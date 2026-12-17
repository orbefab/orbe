# Temperature and pressure on a DevKitC-1

The sketch is Adafruit's BMP280 example, built with Adafruit BMP280 3.0.0, Adafruit BusIO 1.17.4 and Adafruit Unified Sensor 1.1.15, and it prints temperature and pressure on Serial. The module's VCC goes to 3V3, and SDA and SCL go to GPIO8 and GPIO9, Wire's default pins on this board.

`orbe set temperature` and `orbe set pressure` change what it prints, with pressure in Pa. The stock sketch warns `config_in_normal` once, because the library writes `config` while the chip runs in normal mode.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/bmp280` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
