# Cupboard light with a motion sensor on a Pro Mini

Four AA cells feed RAW and an HC-SR501 motion sensor, whose OUT goes to pin 12. When the door opens, three white LEDs on pins 9, 6 and 5 fade up, each through 100 ohm, and they fade out when the sensor lets go. The scene shortens the sensor's one-minute warm-up to 2 s, and `orbe set @pir.motion true` stands for someone opening the door.

The Pro Mini has no USB, so load the sketch through a 5 V USB serial adapter on its six end pins, with the pack unplugged, and pick "Arduino Pro or Pro Mini" in the Arduino IDE.

```sh
# Rebuild build/ after you change the sketch, with the runtime firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:pro:cpu=16MHzatmega328 --output-dir build firmware/light
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
