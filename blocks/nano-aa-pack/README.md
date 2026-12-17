# 4xAA 6 V battery pack and SG90 servo on a Nano

A 4xAA pack powers an SG90 servo on its own 6 V rail and shares only ground with the Nano on USB. The sketch swings the servo between 0° and 180° with the Servo library, and a 10k and 10k divider brings half the pack voltage to A0, which it prints as `pack=<V>V`.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/pack` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
