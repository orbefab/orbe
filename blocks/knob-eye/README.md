# Robot's eye on a round knob display

The Guition JC3636K718 holds everything the sketch drives, so the scene is the board alone. The eye looks where a finger touches the glass, blinks by itself, and changes color with each click of the ring, and the lights on the side it looks at glow the most. `draw.h` paints the iris once and then sends the screen only the part that changed. Touch it with `orbe press @eye.tp 300 180` and `orbe release @eye.tp`, and turn the ring with `orbe set @eye.detents 1`.

```sh
# Rebuild build/ after you change the sketch, with the core firmware/NOTICE names.
arduino-cli compile --fqbn esp32:esp32:esp32s3:CDCOnBoot=cdc,USBMode=hwcdc,FlashSize=16M,PSRAM=opi --output-dir build firmware/eye
```
