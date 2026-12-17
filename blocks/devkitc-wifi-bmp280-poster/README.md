# BMP280 readings over HTTPS

The sketch joins the Wi-Fi network `orbe-lab`, reads a GY-BMP280-3.3 on GPIO8 (SDA) and GPIO9 (SCL), and POSTs each reading to `https://api.orbe.test/readings` at the interval it GETs from `http://plain.orbe.test/config`. It pins the Orbe test CA with `setCACert`, whose private key is public, so never trust that CA outside the simulation. It is built with Adafruit BMP280 3.0.0, Adafruit BusIO 1.17.4 and Adafruit Unified Sensor 1.1.15.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/poster` with the libraries `firmware/NOTICE` names.

`orbe skills get wifi` says what the scene's `network` runs, and `orbe test` runs the tests.
