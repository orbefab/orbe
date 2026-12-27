#include <Wire.h>

// Asks every 3 ms for a module at 0x11, which nothing answers. Its address byte is mostly lows.
void setup() {
  Wire.begin();
}

void loop() {
  Wire.beginTransmission(0x11);
  Wire.endTransmission();
  delayMicroseconds(2950);
}
