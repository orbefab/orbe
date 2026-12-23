# Wi-Fi thermostat on a round knob display

The Guition JC3636K718 holds everything the sketch drives, and the scene's network stands for the house, with a Wi-Fi network and an MQTT broker. A sensor in the room says how warm it is on `home/room/temperature`, and the thermostat answers `on` or `off` on `home/room/heat`. Turn the ring with `orbe set @dial.detents 4`, and warm the room with `orbe set network.mqtt.publish home/room/temperature 21.0`. The sketch draws with LVGL 9.3.0, and `lv_conf.h` belongs beside the `lvgl` folder in your libraries.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
# PartitionScheme gives the app 3 MB of the 16 MB flash, so your own code has room to grow.
arduino-cli compile --fqbn esp32:esp32:esp32s3:CDCOnBoot=cdc,USBMode=hwcdc,FlashSize=16M,PartitionScheme=app3M_fat9M_16MB --output-dir build firmware/thermostat
```
