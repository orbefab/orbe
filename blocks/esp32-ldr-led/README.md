# Light sensor that dims an LED on an ESP32-DevKitC

The LED glows full in the dark, dims as the room gets brighter and goes out in good light. A photoresistor and a 10k resistor share 3.3 V, so GPIO34 sees a higher voltage in more light, and the sketch dims the LED on GPIO26 with PWM. GPIO34 belongs to ADC1, the converter that keeps reading while Wi-Fi runs. Wi-Fi takes the other one, ADC2, for itself, so the sensor can stay where it is when you add Wi-Fi.

```sh
# Rebuild build/ after you change the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32 --output-dir build firmware/dimmer
```

`orbe set light 10` darkens the room. Check the scene with `orbe check scene.jsonc` and run its tests with `orbe test`.
