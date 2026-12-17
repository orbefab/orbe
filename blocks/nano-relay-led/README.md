# Relay and LED on a Nano

D2 turns the relay module on and off once a second, and COM and NO switch the LED from the 5 V rail through 220 ohm. The module lies beside the breadboard, with jumpers to its header pins and its screw terminal.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/relay` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
