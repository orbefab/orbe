# Wi-Fi clock on a DevKitC-1

The sketch joins the Wi-Fi network `orbe-lab`, asks `pool.ntp.org` for the time over SNTP with `configTime`, and draws the UTC date and the time as HH:MM on a 128 x 64 SSD1306 OLED. The OLED sits on Wire's default pins on this board, GPIO8 (SDA) and GPIO9 (SCL), at 3.3 V.

The scene's `network` key runs the access point and the time server. Its clock starts at 2026-03-14T09:26:00Z, so the screen shows 09:26 once SNTP answers, about 3 s after power-on. The board gets 192.168.1.100 over DHCP.

A whole frame is 1 KB over I2C, and the simulation runs much slower than real time while the bus is busy. So the panel stays dark until the sketch knows the time, then gets one whole frame, and after that only the characters that change when the minute changes.

`orbe set network.aps.home.up false` takes the access point down. The board leaves, and the clock keeps its time. `orbe set network.aps.home.up true` brings it back, and the board joins again. `orbe skills get wifi` says what else the network does.

Rebuild `firmware/clock/clock.ino` for `esp32:esp32:esp32s3` with Adafruit SSD1306 2.5.17, Adafruit GFX 1.13.0 and Adafruit BusIO 1.17.4, the libraries the image was built with. `firmware/NOTICE` names those archives.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
