# Treasure finder with GPS

Write the treasure's place in the sketch. The display shows how far it is and which way to walk, and the LED lights within 20 m. It uses TinyGPSPlus 1.0.3 and LiquidCrystal_I2C 2.0.0.

On the desk, plug the antenna in and lay it by a window with its white side up. The first fix can take minutes. The green light on the module blinks once it has one.

The module's RX takes 3.3 V only. Leave it unwired, as here.

In orbe, `set @gps.latitude 47.2941` walks to the treasure, and `set @gps.fix false` hides the sky.

```sh
# Rebuild build/ after you change the sketch, with the libraries firmware/NOTICE names.
arduino-cli compile --fqbn arduino:avr:nano --output-dir build firmware/treasure-finder
```
