# Snake on a DevKitC-1

The game starts by itself on a 240 x 240 ST7789 screen, a KY-023 thumb stick steers the snake to the apples, and a press of the stick plays again after it bites itself. The screen sits on SPI2, with DIN on GPIO11 and CLK on GPIO12, and the stick reads on GPIO7, GPIO8 and GPIO15. The sketch uses Adafruit ST7789 1.12.0 and Adafruit GFX 1.13.0, and sends the screen only the squares that changed. Steer with `orbe set @stick.x.position 0.1` for up and `0.9` for down, and with `@stick.y.position` for right and left.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn esp32:esp32:esp32s3 --output-dir build firmware/snake
```
