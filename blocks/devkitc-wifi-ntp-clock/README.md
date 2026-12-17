# Wi-Fi clock on a DevKitC-1

The sketch joins the Wi-Fi network `orbe-lab`, sets its clock over SNTP and draws the UTC date and HH:MM on an SSD1306 OLED on GPIO8 (SDA) and GPIO9 (SCL). A whole frame is slow to simulate, so the panel stays dark until SNTP answers, a few seconds in, and then only changed characters are sent. It is built with Adafruit SSD1306 2.5.17, Adafruit GFX 1.13.0 and Adafruit BusIO 1.17.4.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/clock` with the libraries `firmware/NOTICE` names.

`orbe skills get wifi` says what the scene's `network` runs, and `orbe test` runs the tests.
