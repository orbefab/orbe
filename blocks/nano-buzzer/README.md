# Buzzer on a Nano

D8 plays 440 Hz for 200 ms, rests, plays 880 Hz for 200 ms and rests. A 2N2222 switches the buzzer from the Nano's 5 V pin through 10 ohm, and D8 drives only the base, through 1 kohm.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
