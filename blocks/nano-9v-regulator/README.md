# 9 V battery and LM7805 regulator on a Nano

A 9 V battery powers an LM7805 that lights a green LED through 470 ohm, and it feeds the Nano's VIN pin too, with no USB cable, so the battery alone runs the board. A 10k and 10k divider brings half the battery voltage to A0, and the sketch prints `bat=<V>V` on Serial.

Holding `btn1` turns on an IRLZ44N that switches a 25 ohm load across the battery, so the 9 V rail sags while both 5 V rails hold. The load wired through the button instead warns `rating.current` on `btn1.i`: its contacts are rated for 50 mA, and at 330 mA they tend to pit and stick after repeated presses.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/regulator
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
