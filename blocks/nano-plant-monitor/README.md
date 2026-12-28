# Plant monitor on a Nano

A capacitive soil moisture sensor feeds A0, and an LED on D2 lights when the plant needs water. `orbe set @soil.moisture 0.1` dries the soil and the LED comes on, and it stays on until the soil is over 40 percent.

Your sensor has its own dry and wet readings: print `analogRead(A0)` in dry and in wet soil, and write the two numbers at the top of the sketch. Keep the soil and the water below the line across the blade.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/plant
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
