#include <Wire.h>

// Writes a register address with no STOP, turns the TWI off, and leaves A4 and A5 pulled up.
void setup() {
  Wire.begin();
  Wire.beginTransmission(0x76);
  Wire.write(0xD0);
  Wire.endTransmission(false);
  Wire.end();
  pinMode(A4, INPUT_PULLUP);
  pinMode(A5, INPUT_PULLUP);
}

void loop() {}
