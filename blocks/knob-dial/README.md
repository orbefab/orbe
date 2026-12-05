# Dial on a round knob display

The Guition JC3636K718 holds everything the sketch drives, so the scene is the board alone. The sketch draws an arc and a value with LVGL 9.3.0 on the round 360 x 360 screen from two draw buffers in PSRAM, and redraws only when the value or the colour changes. Each detent moves the value by 5 from 0 to 100, the ring of 12 LEDs lights in proportion, and a tap on the glass switches between warm and cool. Turn it with `orbe set @knob.detents 7`, tap with `orbe press @knob.tp 180 300` and `orbe release @knob.tp`, and run its tests with `orbe test`.
