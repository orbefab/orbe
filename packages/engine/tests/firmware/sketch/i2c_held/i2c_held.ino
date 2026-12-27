// Leaves a BMP280 holding SDA low in the middle of a byte of zeros, three times over: with a
// repeated START after an ACK that asked for the byte, with TWEN cleared, and with a watchdog
// reset. Each time it asks for the chip ID on the stuck bus. The first two times it then frees the
// bus with nine clocks by hand, and asks again.
#include <EEPROM.h>
#include <avr/wdt.h>

static uint8_t twi(uint8_t flags) {
  TWCR = _BV(TWINT) | _BV(TWEN) | flags;
  for (uint16_t n = 0; n < 1000; n++) {
    if (TWCR & _BV(TWINT)) return TWSR & 0xF8;
  }
  return 0xFF;
}

static uint8_t send(uint8_t byte) {
  TWDR = byte;
  return twi(0);
}

static void ask(uint8_t reg) {
  Serial.print(twi(_BV(TWSTA)), HEX);
  Serial.print(send(0x76 << 1), HEX);
  Serial.print(send(reg), HEX);
  Serial.print(twi(_BV(TWSTA)), HEX);
  Serial.print(send(0x76 << 1 | 1), HEX);
}

static void id() {
  ask(0xD0);
  Serial.print(twi(0), HEX);
  Serial.println(TWDR, HEX);
  TWCR = _BV(TWINT) | _BV(TWSTO) | _BV(TWEN);
  delayMicroseconds(50);
  TWCR = 0;
}

static void clocks() {
  for (uint8_t k = 0; k < 9; k++) {
    digitalWrite(SCL, LOW);
    pinMode(SCL, OUTPUT);
    delayMicroseconds(5);
    pinMode(SCL, INPUT_PULLUP);
    delayMicroseconds(5);
  }
}

void setup() {
  wdt_disable();
  Serial.begin(500000);
  digitalWrite(SDA, HIGH);
  digitalWrite(SCL, HIGH);
  TWBR = 72;
  if (EEPROM.read(0) == 1) {
    id();
    return;
  }
  EEPROM.write(0, 1);
  id();
  ask(0xF4);
  twi(_BV(TWEA));
  Serial.println(twi(_BV(TWSTA)), HEX);
  TWCR = 0;
  id();
  clocks();
  id();
  ask(0xF4);
  TWCR = _BV(TWINT) | _BV(TWEN) | _BV(TWEA);
  delayMicroseconds(45);
  TWCR = 0;
  id();
  clocks();
  id();
  ask(0xF4);
  twi(_BV(TWEA));
  wdt_enable(WDTO_15MS);
  for (;;) {}
}

void loop() {}
