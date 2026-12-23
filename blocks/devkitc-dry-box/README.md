# Filament dry box on a DevKitC-1

A GY-BME280-3.3 on GPIO8 and GPIO9 reads the air in the box twice a second, and an ST7789 screen on SPI2 shows how damp it is. At 40 % the screen turns red and GPIO7 starts the 5 V fan motor through an IRLZ44N, and the fan runs until the air is down to 20 % or the sensor stops answering. Put in a damp spool with `orbe set humidity 52`, and dry the box with `orbe set humidity 19`. The sketch uses LVGL 9.3.0, whose `lv_conf.h` belongs beside the `lvgl` folder in your libraries, with Adafruit ST7789 1.12.0 and Adafruit BME280 2.3.0.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/drybox
```
