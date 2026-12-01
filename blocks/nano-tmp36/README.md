# TMP36 thermometer on a Nano

The TMP36 runs from the Nano's 5 V rail and feeds A0 directly. The sketch reads A0 every 20 ms and prints `voltage=<V> V, temp=<degC> C` at 115200 baud when the reading changes.

`orbe set temperature 40` warms the room and the printed temperature follows.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
