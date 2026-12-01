# SG90 servo sweep on a Nano

The sketch sweeps an SG90 on D9 from 0° to 180° and back with the Servo library, one degree every 15 ms. Three jumpers run from the servo's connector: SIGNAL to D9, VCC to the 5 V rail and GND to the ground rail.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
