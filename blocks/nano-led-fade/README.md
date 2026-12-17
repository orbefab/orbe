# LED fade on a Nano

The sketch steps `analogWrite` on D9 from 0 to 255 and back by 5 every 30 ms, so the LED fades up and down about every 3 seconds. A 220 ohm resistor sets the LED's current.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/fade
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
