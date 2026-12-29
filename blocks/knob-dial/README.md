# Dial on a round knob display

The Guition JC3636K718 holds everything the sketch drives, so the scene is the board alone. The sketch sends the glass the settings in `glass_settings.h`, then draws an arc and a value with LVGL 9.3.0 from two draw buffers in PSRAM when the value or the colour changes. Each detent moves the value by 5 from 0 to 100, the ring of 12 LEDs lights in proportion, and a tap on the glass switches between warm and cool. Turn it with `orbe set @knob.detents 7` or by dragging its ring in the 3D page, tap with `orbe press @knob.tp 180 300` and `orbe release @knob.tp`, and run its tests with `orbe test`.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn esp32:esp32:esp32s3:CDCOnBoot=cdc,USBMode=hwcdc,FlashSize=16M,PSRAM=opi --output-dir build firmware/dial
```
