# DC motor speed control on a Nano

An IRLZ44N logic-level MOSFET switches a small DC motor on its low side from a 4xAA 6 V pack, driven by PWM on D9 through 220 ohm, and a 1N4007 across the motor carries its current when the MOSFET turns off. The sketch runs the motor at full duty, lets it coast, then at half and an eighth of the duty, and prints each duty to serial. The motor runs on full physics, its winding, back-EMF, inertia and friction solved with the circuit, and reads `rpm`.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/motor` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
