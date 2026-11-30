# BMP280 readings over HTTPS

The sketch joins the Wi-Fi network `orbe-lab`, reads a GY-BMP280-3.3 over I2C, and POSTs each reading as JSON, such as `{"temp":25.00,"pressure":101325.05}`, to `https://api.orbe.test/readings`. It first GETs `http://plain.orbe.test/config` over plain HTTP and takes its posting interval, 5 s, from there.

The module is wired as in the Block `devkitc-gy-bmp280`: VCC to 3V3, GND to GND, and SDA and SCL to GPIO8 and GPIO9. It pulls SDO to ground, so the sketch calls `begin(0x76)`.

The scene's `network` key runs both servers. `api.orbe.test` serves HTTPS only, with a certificate the Orbe test CA signed, and the sketch pins that CA with `setCACert`. The CA's private key is public, so the CA is for the simulation only: never trust it on a real machine, and pin your own server's CA on a real board.

`orbe get network.http` lists each request and its body. `orbe set temperature 30` changes what the next POST carries. `orbe skills get wifi` says what else the network does.

Rebuild `firmware/poster/poster.ino` for `esp32:esp32:esp32s3` with Adafruit BMP280 3.0.0, Adafruit BusIO 1.17.4 and Adafruit Unified Sensor 1.1.15, the libraries the image was built with. `firmware/NOTICE` names those archives.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
