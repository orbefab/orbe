# Count on a 7-segment display

The sketch counts 0 to 9 on segments a to g, driven from D2 to D8, one digit every 200 ms. A 330 ohm resistor on each segment keeps the current under the segment's rating and the Nano pin's.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
