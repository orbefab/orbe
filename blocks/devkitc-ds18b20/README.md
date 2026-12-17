# Two DS18B20 thermometers on a DevKitC-1

Two DS18B20 sensors share one 1-Wire bus on GPIO4, with a 4.7k pull-up to 3V3, and both run from 3V3 so the bus stays within the ESP32-S3's pin rating. The sketch uses OneWire 2.3.8 and DallasTemperature 4.0.4 to find both sensors, prints each ROM once, then prints both temperatures every 3 seconds.

`orbe set temperature 37.5` warms the room, and both readings follow by the next conversion.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/ds18b20` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
