// Talks to one device in each SPI mode, on a CS pin each, at speeds from 100 kHz to 80 MHz, and on
// the second bus with the controller's own CS. Each device answers the byte it got before, and
// 0x5a to the first.
#include <SPI.h>

const int chips[] = {5, 4, 16, 17};
SPIClass other(HSPI);
uint8_t out[300], in[300];

int right(int count) {
  int right = 0;
  for (int i = 0; i < count; i++) right += in[i] == (i ? out[i - 1] : 0x5a);
  return right;
}

void setup() {
  Serial.begin(115200);
  for (int pin : chips) {
    pinMode(pin, OUTPUT);
    digitalWrite(pin, HIGH);
  }
  for (int i = 0; i < 300; i++) out[i] = i * 7 + 1;
  SPI.begin();
  for (int mode = SPI_MODE0; mode <= SPI_MODE3; mode++) {
    for (int order : {SPI_MSBFIRST, SPI_LSBFIRST}) {
      SPI.beginTransaction(SPISettings(1000000, order, mode));
      digitalWrite(chips[mode], LOW);
      int byte = SPI.transfer(0xa5);
      int word = SPI.transfer16(0x1234);
      unsigned last = SPI.transfer32(0xdeadbeef);
      digitalWrite(chips[mode], HIGH);
      SPI.endTransaction();
      Serial.printf("mode %d order %d: %02x %04x %08x\n", mode, order, byte, word, last);
    }
  }
  for (int mhz10 : {1, 10, 80, 200, 270, 400, 800}) {
    SPI.beginTransaction(SPISettings(mhz10 * 100000, SPI_MSBFIRST, SPI_MODE0));
    digitalWrite(5, LOW);
    SPI.transferBytes(out, in, 100);
    digitalWrite(5, HIGH);
    SPI.endTransaction();
    Serial.printf("%d.%d MHz: %d right\n", mhz10 / 10, mhz10 % 10, right(100));
  }

  // The writes with no read, and the 16-bit pixels, whose high byte goes first.
  uint16_t pixels[] = {0x0102, 0x0304, 0x0506};
  SPI.beginTransaction(SPISettings(20000000, SPI_MSBFIRST, SPI_MODE0));
  digitalWrite(5, LOW);
  SPI.write(0x11);
  SPI.write16(0x2233);
  SPI.write32(0x44556677);
  SPI.writeBytes(out, 5);
  SPI.writePixels(pixels, 6);
  uint8_t pattern[] = {0xc0, 0xde};
  SPI.writePattern(pattern, 2, 3);
  digitalWrite(5, HIGH);
  SPI.endTransaction();

  other.begin(14, 12, 13, 15);
  other.setHwCs(true);
  other.beginTransaction(SPISettings(4000000, SPI_MSBFIRST, SPI_MODE0));
  other.transferBytes(out, in, 3);
  Serial.printf("CS of its own: %d right\n", right(3));
  other.endTransaction();
  other.end();
  other.begin(25, 26, 27, 33);
  other.setHwCs(true);
  other.beginTransaction(SPISettings(4000000, SPI_MSBFIRST, SPI_MODE0));
  other.transferBytes(out, in, 3);
  Serial.printf("on other pins: %d right\n", right(3));
  other.endTransaction();
  Serial.println("done");
}

void loop() {}
