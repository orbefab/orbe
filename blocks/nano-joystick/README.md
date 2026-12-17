# 2-axis thumb joystick on a Nano

The joystick runs from 5 V, its VRX and VRY go to A0 and A1, and SW goes to D2 with `INPUT_PULLUP`, so a press reads low. The sketch prints `x=<0..1023> y=<0..1023> btn=<0|1>` at 115200 baud whenever an axis or the button changes, and lights the L LED while the stick is pressed.

`orbe set @joy.x.position 0.9` and `orbe press @joy.sw` drive it from the CLI.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/joystick` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
