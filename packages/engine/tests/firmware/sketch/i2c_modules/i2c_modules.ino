#include <Wire.h>

// Asks a display at 0x3C and a motion sensor at 0x68 over and over, and prints what each said.
// The third argument of setWireTimeout is Wire's own way out of a bus that no longer moves.
void setup() {
  Serial.begin(115200);
  Wire.begin();
  Wire.setWireTimeout(3000, true);
}

void loop() {
  Wire.beginTransmission(0x3C);
  Wire.write(0x00);
  Wire.write(0xE3);
  Serial.print(Wire.endTransmission());
  Wire.beginTransmission(0x68);
  Wire.write(0x75);
  Serial.print(Wire.endTransmission(false));
  Wire.requestFrom(0x68, 1);
  Serial.print(' ');
  Serial.println(Wire.available() ? Wire.read() : -1);
}
