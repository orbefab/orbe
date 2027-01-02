# Relay and LED on a Nano

D2 turns the relay module on and off once a second, and COM and NO switch the LED from the 5 V rail through 220 ohm. The module lies beside the breadboard, with jumpers to its header pins and its screw terminal.

Wall power: orbe checks low voltage only. Before wall power goes on the contacts, remove every board wire from them, and have someone qualified wire it.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/relay
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
