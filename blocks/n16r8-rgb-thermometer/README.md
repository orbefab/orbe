# Thermometer light on an ESP32-S3 N16R8 board

A DS18B20 on the pin marked 4, with a 4.7k pull-up to 3V3, measures the room every 2 seconds. The board's own RGB LED shows it: blue below 18 °C, green to 25 °C, orange to 30 °C and red above. That LED needs the two small pads marked RGB joined with solder, and many boards come with them open. `orbe set temperature 31` warms the room, and the LED turns red.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/thermometer
```
