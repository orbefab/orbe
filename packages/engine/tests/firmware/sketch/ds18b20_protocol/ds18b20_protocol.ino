#include <OneWire.h>

static const uint8_t PIN_DQ = 2;
static OneWire wire(PIN_DQ);

static void printHexByte(uint8_t b) {
  if (b < 0x10) {
    Serial.print('0');
  }
  Serial.print(b, HEX);
}

static bool readFullScratchpad(uint8_t sp[9]) {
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

  // 1. Write Scratchpad with scrambled reserved config bits (0xA5 -> 0x3F, then 0x00 -> 0x1F).
  wire.reset();
  wire.skip();
  wire.write(0x4E);
  wire.write(30);
  wire.write(10);
  wire.write(0xA5);
  bool ok1 = readFullScratchpad(sp);
  Serial.print(F("mask1="));
  Serial.print(ok1 ? 1 : 0);
  Serial.print(':');
  printHexByte(sp[4]);
  Serial.println();

  wire.reset();
  wire.skip();
  wire.write(0x4E);
  wire.write(30);
  wire.write(10);
  wire.write(0x00);
  bool ok2 = readFullScratchpad(sp);
  Serial.print(F("mask2="));
  Serial.print(ok2 ? 1 : 0);
  Serial.print(':');
  printHexByte(sp[4]);
  Serial.println();

  // 2. Reset in the middle of a Read Scratchpad after 2 bytes, then full read succeeds.
  wire.reset();
  wire.skip();
  wire.write(0xBE);
  uint8_t mid0 = wire.read();
  uint8_t mid1 = wire.read();
  uint8_t mid_rst = wire.reset();
  bool ok3 = readFullScratchpad(sp);
  Serial.print(F("mid="));
  printHexByte(mid1);
  printHexByte(mid0);
  Serial.print(':');
  Serial.print(mid_rst);
  Serial.print(':');
  Serial.println(ok3 ? 1 : 0);

  // 3. Start 9-bit Convert T (93.75 ms), interrupt after 10 ms with Reset + Read Scratchpad:
  //    returns stale +85 C (0x0550) and warns `converting`, while conversion keeps running.
  wire.reset();
  wire.skip();
  wire.write(0x44);
  delay(10);
  bool ok_stale = readFullScratchpad(sp);
  Serial.print(F("stale="));
  Serial.print(ok_stale ? 1 : 0);
  Serial.print(':');
  printHexByte(sp[1]);
  printHexByte(sp[0]);
  Serial.println();

  // Wait past 93.75 ms so the background conversion finishes, then read fresh 9-bit value.
  delay(100);
  bool ok_done = readFullScratchpad(sp);
  Serial.print(F("done="));
  Serial.print(ok_done ? 1 : 0);
  Serial.print(':');
  printHexByte(sp[1]);
  printHexByte(sp[0]);
  Serial.println();
}

void loop() {
  delay(250);
}
