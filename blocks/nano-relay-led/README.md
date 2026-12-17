# Relay and LED on a Nano

D2 turns the relay module on and off once a second, and COM and NO switch the LED from the 5 V rail through 220 ohm. The module lies beside the breadboard, with jumpers to its header pins and its screw terminal.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/relay
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
