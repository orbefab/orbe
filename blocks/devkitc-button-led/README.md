# Button and RGB LED on a DevKitC-1

A button on GPIO4 shorts that pin to ground. The chip's pull-up holds it high while the button is open. GPIO38 drives the board's RGB LED.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/button
```

Check it with `orbe check scene.jsonc` and run its tests with `orbe test`.
