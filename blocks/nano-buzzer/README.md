# Buzzer on a Nano

D8 plays 440 Hz for 200 ms, rests, plays 880 Hz for 200 ms and rests. A 2N2222 switches the buzzer from the Nano's 5 V pin through 10 ohm, and D8 drives only the base, through 1 kohm. A 1N4007 across the buzzer carries the coil's current each time the transistor turns off, so the collector stays under 6 V.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/tune
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
