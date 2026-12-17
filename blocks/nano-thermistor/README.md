# Thermistor thermometer on a Nano

A 10k NTC thermistor sits above a 10k resistor from 5 V to ground, feeding A0. The sketch converts A0 to degrees with the B equation, prints `temp=<degC> C` at 115200 baud when the rounded reading changes, and lights the red LED on D9 at 30 °C or above.

`orbe set temperature 40` warms the room and lights the LED.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/thermistor` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
