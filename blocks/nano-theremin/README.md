# Theremin on a Nano

An HC-SR04 on `D9` and `D10` measures how far your hand is, and the buzzer on `D8` plays a higher note the closer it comes, while the 16 lights on `D6` fill from violet to red. The sketch pings every 60 ms and uses Adafruit NeoPixel 1.15.5 for the ring. A 2N2222 switches the buzzer from 5 V, with 10 ohm in series and a 1N4007 across it. A common shortcut puts the buzzer straight on `D8`. orbe warns about it with `rating.current`, since the pin would carry about 52 mA and is rated for 40 mA, which can damage it over time.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/theremin
```
