// Writes a display and reads an MPU-6050 through the TWI's own registers at 400 kHz, and then reads
// the chip's 1.1 V reference against its supply, as a sketch that calls analogRead() after its bus
// calls does. It prints each reading.

static uint8_t twi(uint8_t flags) {
  TWCR = _BV(TWINT) | _BV(TWEN) | flags;
  while (!(TWCR & _BV(TWINT))) {}
  return TWSR & 0xF8;
}

static uint8_t send(uint8_t byte) {
  TWDR = byte;
  return twi(0);
}

static void stop() {
  TWCR = _BV(TWINT) | _BV(TWSTO) | _BV(TWEN);
  while (TWCR & _BV(TWSTO)) {}
}

static void write(uint8_t address, const uint8_t *bytes, uint8_t count) {
  twi(_BV(TWSTA));
  uint8_t status = send(address << 1);
  while (count-- && status != 0x20) status = send(*bytes++);
  stop();
}

static void read(uint8_t address, uint8_t reg) {
  twi(_BV(TWSTA));
  if (send(address << 1) == 0x18) {
    send(reg);
    twi(_BV(TWSTA));
    send(address << 1 | 1);
    twi(0);
  }
  stop();
}

static int reading() {
  ADCSRA |= _BV(ADSC);
  while (ADCSRA & _BV(ADSC)) {}
  return ADC;
}

void setup() {
  Serial.begin(500000);
  digitalWrite(SDA, HIGH);
  digitalWrite(SCL, HIGH);
  TWBR = 12;
  ADMUX = _BV(REFS0) | 0x0E;
}

void loop() {
  static const uint8_t wake[] = {0x6B, 0};
  static const uint8_t on[] = {0, 0x8D, 0x14, 0xAF};
  static const uint8_t lit[] = {0x40, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0xFF};
  write(0x68, wake, sizeof wake);
  write(0x3C, on, sizeof on);
  write(0x3C, lit, sizeof lit);
  read(0x68, 0x75);
  Serial.println(reading());
}
