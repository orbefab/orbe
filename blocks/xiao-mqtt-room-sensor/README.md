# Room sensor over MQTT on a XIAO ESP32S3

A XIAO ESP32S3 reads a BME280 module on D4 (SDA) and D5 (SCL), joins the Wi-Fi network `orbe-lab` and publishes to `mqtt.orbe.test` every 5 seconds: `room/temperature` in °C, `room/humidity` in % and `room/pressure` in hPa. The yellow LED blinks with each report. `orbe set temperature 28` warms the room.

For your own room, press on the antenna and change the three names at the top of `firmware/room/room.ino`.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn esp32:esp32:XIAO_ESP32S3:USBMode=hwcdc --output-dir build firmware/room
```

In the Arduino IDE, pick XIAO_ESP32S3 and set USB Mode to "Hardware CDC and JTAG". Check the Block with `orbe check scene.jsonc` and run its tests with `orbe test`.
