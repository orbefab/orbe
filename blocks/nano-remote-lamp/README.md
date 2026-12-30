# IR remote RGB lamp on a Nano

KY-022 `S` goes to A0, `+` to 5V, `-` to GND (blue 1838 boards swap these; go by the print). RGB LED R, G, B go to D5, D9, D6 through resistors, off D3 and D11, which IRremote's Timer2 takes.

`play` toggles on/off, `k0` turns off, `k1` to `k7` pick colours, and `plus`/`minus` step or hold brightness. Try `orbe press @remote.k1`.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/remote-lamp
```

Check with `orbe check scene.jsonc` and test with `orbe test`.
