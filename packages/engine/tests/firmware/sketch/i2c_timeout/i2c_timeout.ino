#include <Wire.h>

// Talks to address 0x3C at 400 kHz every 2 ms, with a 3 ms timeout that resets the TWI, and
// prints each error with the timeout flag. Then it prints the bit rate register.
void setup() {
  Serial.begin(115200);
  Wire.begin();
  Wire.setClock(400000);
  Wire.setWireTimeout(3000, true);
  for (byte i = 0; i < 8; i++) {
    Wire.beginTransmission(0x3C);
    byte error = Wire.endTransmission();
    Serial.print(error);
    Serial.print(Wire.getWireTimeoutFlag() ? "t " : " ");
    Wire.clearWireTimeoutFlag();
    delay(2);
  }
  Serial.println(TWBR);
}

void loop() {}
