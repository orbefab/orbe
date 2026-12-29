# Water alarm on a Nano

A water level sensor feeds A0, and a passive buzzer on D8 beeps while there is water on its traces. `orbe set @sensor.water 0.3` lets the water rise, and 0 dries it.

Print `analogRead(A0)` with your sensor dry and wet, and write two numbers in between at the top of the sketch. Keep water off the parts and pins above the traces. Take it out and dry it after an alarm, since current eats wet traces within weeks.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/water
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
