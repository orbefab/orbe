# PIR motion sensor and LED on a Nano

An HC-SR501 PIR sensor runs from 5V, and its 3.3 V OUT goes to D2, while a 220 ohm resistor sets the current of the LED on D13. The sketch lights the LED while OUT reads high and prints when motion starts and ends. The scene shortens the sensor's one-minute warm-up to 2 s, and `orbe set @pir.motion true` stands for someone walking past.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/pir` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
