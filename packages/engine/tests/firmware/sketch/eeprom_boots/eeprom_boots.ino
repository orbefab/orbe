#include <EEPROM.h>

// Counts its starts in EEPROM byte 0 and prints the count. An erased byte reads 0xFF, which
// counts as no start yet.
void setup() {
  byte boots = EEPROM.read(0);
  if (boots == 0xFF) {
    boots = 0;
  }
  boots++;
  EEPROM.write(0, boots);
  Serial.begin(115200);
  Serial.print("boot ");
  Serial.println(boots);
}

void loop() {}
