# HC-SR04 ultrasonic distance sensor on a Nano

An HC-SR04 ultrasonic distance sensor sits on a 400-point breadboard beside an Arduino Nano, powered from 5 V with `TRIG` on `D9` and `ECHO` on `D10`. The sketch pulses `TRIG` high for 10 us, times the `ECHO` pulse with `pulseIn`, and prints the distance in centimetres (or `Out of range` past 4 m) over Serial at 115200 baud using only the standard Arduino AVR runtime. Change `@us.distance` with `orbe set`, in a `.test`, or from the viewer's Inputs card to steer the reading while the circuit runs.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/ultrasonic` with the libraries `firmware/NOTICE` names.
