# Room temperature alarm on an ESP32 DevKit V1

A DHT11 on D4 prints temperature and humidity, and the blue LED on D2 blinks above 28 °C. Wire `3V3` to `VDD`, `D4` to `DATA` with a 4.7k pull-up to `3V3`, and `GND` to `GND`. Uses Adafruit's DHT sensor library and Adafruit Unified Sensor.

Check your board's USB chip, port, pin count and D2 LED, as clones vary. A 3-pin DHT11 module already has a pull-up and uses its own pin order, so omit the resistor and check its labels.

```sh
# Rebuild build/ after you change the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32doit-devkit-v1 --output-dir build firmware/alarm
```

Run `orbe check scene.jsonc` and `orbe test`.
