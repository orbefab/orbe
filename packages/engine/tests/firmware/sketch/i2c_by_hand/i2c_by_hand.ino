// Reads a BMP280's chip ID over and over through the TWI's own registers at 400 kHz. It waits
// after each ACK of the register address, where SCL stays low and the sensor lets SDA go, and
// prints each byte while the next one goes out.

static uint8_t twi(uint8_t flags) {
  TWCR = _BV(TWINT) | _BV(TWEN) | flags;
  while (!(TWCR & _BV(TWINT))) {}
  return TWSR & 0xF8;
}

static uint8_t send(uint8_t byte) {
  TWDR = byte;
  return twi(0);
}

void setup() {
  Serial.begin(500000);
  digitalWrite(SDA, HIGH);
  digitalWrite(SCL, HIGH);
  TWBR = 12;
}

void loop() {
  Serial.write(twi(_BV(TWSTA)));
  Serial.write(send(0x76 << 1));
  Serial.write(send(0xD0));
  delayMicroseconds(100);
  Serial.write(twi(_BV(TWSTA)));
  Serial.write(send(0x76 << 1 | 1));
  twi(0);
  Serial.write(TWDR);
  TWCR = _BV(TWINT) | _BV(TWSTO) | _BV(TWEN);
  while (TWCR & _BV(TWSTO)) {}
}
