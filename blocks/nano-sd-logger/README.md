# Temperature logger on a microSD card

The Nano reads a TMP36 on A0 once a second and adds a line such as `3,24.8` to `log.csv` on the card. A blue 5 V microSD module holds the card, on D10 to D13, and the sketch uses the Arduino `SD` library. With the card out it prints `no card` and tries again.

`orbe get @sd.card log.csv --out log.csv` takes the file out, and `orbe set @sd.card out` pulls the card.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/logger
```
