// Starts the SD card on pin 10 and the one on pin 9, by the SD specification's SPI mode, then
// writes a block to each in turn and reads it back, for as long as it runs. It prints
//   start <pin> ok|none
//   <pin> <block> ok <busy us>|refused|differs|none
#include <SPI.h>

const uint8_t PINS[] = {10, 9};
bool started[2];

uint8_t answer() {
  for (int k = 0; k < 10; k++) {
    uint8_t r = SPI.transfer(0xFF);
    if (!(r & 0x80)) return r;
  }
  return 0xFF;
}

uint8_t command(uint8_t index, uint32_t argument, uint8_t crc = 1) {
  SPI.transfer(0xFF);
  SPI.transfer(0x40 | index);
  for (int k = 24; k >= 0; k -= 8) SPI.transfer(argument >> k);
  SPI.transfer(crc);
  return answer();
}

bool start(uint8_t pin) {
  digitalWrite(pin, LOW);
  bool ok = command(0, 0, 0x95) == 1 && command(8, 0x1AA, 0x87) == 1;
  for (int k = 0; k < 4; k++) SPI.transfer(0xFF);
  unsigned long since = millis();
  while (ok) {
    delay(5);
    command(55, 0);
    if (command(41, 1UL << 30) == 0) break;
    ok = millis() - since < 100;
  }
  digitalWrite(pin, HIGH);
  return ok;
}

uint8_t pattern(uint8_t pin, uint32_t block, int k) { return k * pin + block; }

// Waits up to 100 ms for a byte other than `rest`, with a look each 50 us.
uint8_t wait(uint8_t rest) {
  unsigned long since = millis();
  uint8_t r;
  while ((r = SPI.transfer(0xFF)) == rest && millis() - since < 100) delayMicroseconds(50);
  return r;
}

void turn(uint8_t pin, uint32_t block) {
  Serial.print(pin);
  Serial.print(' ');
  Serial.print(block);
  digitalWrite(pin, LOW);
  uint8_t r = command(24, block);
  if (r == 0) {
    SPI.transfer(0xFE);
    for (int k = 0; k < 512; k++) SPI.transfer(pattern(pin, block, k));
    SPI.transfer16(0xFFFF);
    r = SPI.transfer(0xFF) & 0x1F;
    unsigned long since = micros();
    wait(0);
    unsigned long busy = micros() - since;
    int same = 0;
    if (r == 5 && command(17, block) == 0 && wait(0xFF) == 0xFE) {
      for (int k = 0; k < 512; k++) same += SPI.transfer(0xFF) == pattern(pin, block, k);
      SPI.transfer16(0xFFFF);
    }
    if (same == 512) {
      Serial.print(F(" ok "));
      Serial.println(busy);
    } else {
      Serial.println(F(" differs"));
    }
  } else {
    Serial.println(r == 0xFF ? F(" none") : F(" refused"));
  }
  digitalWrite(pin, HIGH);
}

void setup() {
  Serial.begin(500000);
  for (uint8_t k = 0; k < 2; k++) {
    digitalWrite(PINS[k], HIGH);
    pinMode(PINS[k], OUTPUT);
  }
  SPI.begin();
  SPI.beginTransaction(SPISettings(8000000, MSBFIRST, SPI_MODE0));
  for (int k = 0; k < 10; k++) SPI.transfer(0xFF);
  for (uint8_t k = 0; k < 2; k++) {
    started[k] = start(PINS[k]);
    Serial.print(F("start "));
    Serial.print(PINS[k]);
    Serial.println(started[k] ? F(" ok") : F(" none"));
  }
}

void loop() {
  static uint32_t block = 3;
  for (uint8_t k = 0; k < 2; k++) {
    if (started[k]) turn(PINS[k], block);
  }
  block++;
}
