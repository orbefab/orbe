# KY-040 rotary encoder on a DevKitC-1

The module runs from 3V3, CLK goes to GPIO4, DT to GPIO5 and SW to GPIO6 with `INPUT_PULLUP`, since the board pulls up only CLK and DT. The sketch uses no library: the ESP32-S3's pulse counter, through ESP-IDF's `driver/pulse_cnt.h`, counts each CLK edge up or down by DT's level, one count per detent with clockwise up, and the sketch prints `count=<n> btn=<0|1>` at 115200 baud on every change and zeroes the count on a press.

`orbe set @enc.detents 3` turns the knob three detents clockwise and `orbe press @enc.sw` presses it.

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
