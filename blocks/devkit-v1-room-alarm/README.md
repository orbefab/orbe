# Room temperature alarm on an ESP32 DevKit V1

A DHT11 on D4 prints temperature and humidity, and the blue LED on D2 blinks above 28 °C. Wire `3V3` to `VDD`, `D4` to `DATA` and `GND` to `GND`. Uses Adafruit's DHT sensor library and Adafruit Unified Sensor.

Check your board's USB chip, port, pin count and D2 LED, as clones vary. A 3-pin DHT11 module has its own pull-up and pin order; add a 4.7k pull-up on long wires.

```sh
# Rebuild build/ after you change the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32doit-devkit-v1 --output-dir build firmware/alarm
```

Run `orbe check scene.jsonc` and `orbe test`.
