# Light comparator on a Nano

An LDR above 2.2k to ground feeds an LM358, and a trimmer sets its threshold. The LDR node sits at 2.52 V at the scene's 300 lx, and in the dark the output goes high, a red LED lights, and the sketch prints `dark` and a count, or `light` and a count when it changes back.

`orbe set light 10` darkens the room and the LED comes on. `orbe set @trim.position 0.1` raises the threshold, so the LED comes on in the same light.

To rebuild `build/` after you change the sketch, run `arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/light` with the libraries `firmware/NOTICE` names.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
