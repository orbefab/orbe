# L298N and TT gear motor on a Nano

An L298N module drives a yellow 1:48 TT gear motor from a 4xAA 6 V pack, controlled by a Nano on D9 (ENA), D8 (IN1) and D7 (IN2). The sketch runs forward, half-duty PWM, brake, coast and reverse. Pull the ENA, ENB and 5V-EN jumpers off on the real board, because 6 V is under the 78M05's 7 V minimum and the Nano's 5V pin feeds logic power.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/motor
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
