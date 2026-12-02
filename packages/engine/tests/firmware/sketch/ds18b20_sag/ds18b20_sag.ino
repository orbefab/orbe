#include <OneWire.h>

static const uint8_t PIN_DQ = 2;
static OneWire wire(PIN_DQ);

static void printHexByte(uint8_t b) {
  if (b < 0x10) {
    Serial.print('0');
  }
  Serial.print(b, HEX);
}

static bool readScratch(uint8_t sp[9]) {
  if (!wire.reset()) {
    return false;
  }
  wire.skip();
  wire.write(0xBE);
  for (uint8_t i = 0; i < 9; i++) {
    sp[i] = wire.read();
  }
  return OneWire::crc8(sp, 8) == sp[8];
}

void setup() {
  Serial.begin(115200);
  uint8_t sp[9];

  // Configure 9-bit (93.75 ms) and convert once before sag.
  wire.reset();
  wire.skip();
  wire.write(0x4E);
  wire.write(0x7F);
  wire.write(0x80);
  wire.write(0x1F);

  wire.reset();
  wire.skip();
  wire.write(0x44);
  delay(100);
  bool ok1 = readScratch(sp);
  Serial.print(F("before="));
  Serial.print(ok1 ? 1 : 0);
  Serial.print(':');
  printHexByte(sp[1]);
  printHexByte(sp[0]);
  Serial.println();

  // Wait while supply sags below 2.7 V and recovers to 5 V.
  delay(100);

  // Reading scratchpad right after recovery must show power-on reset +85 C (0x0550).
  bool ok2 = readScratch(sp);
  Serial.print(F("after_sag="));
  Serial.print(ok2 ? 1 : 0);
  Serial.print(':');
  printHexByte(sp[1]);
  printHexByte(sp[0]);
  Serial.println();

  // Re-configure 9-bit (EEPROM still held default 12-bit) and convert again to verify recovery.
  wire.reset();
  wire.skip();
  wire.write(0x4E);
  wire.write(0x7F);
  wire.write(0x80);
  wire.write(0x1F);

  wire.reset();
  wire.skip();
  wire.write(0x44);
  delay(100);
  bool ok3 = readScratch(sp);
  Serial.print(F("recovered="));
  Serial.print(ok3 ? 1 : 0);
  Serial.print(':');
  printHexByte(sp[1]);
  printHexByte(sp[0]);
  Serial.println();
}

void loop() {
  delay(250);
}
